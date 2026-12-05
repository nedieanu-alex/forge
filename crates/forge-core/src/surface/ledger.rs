use serde_json::{Value, json};

use super::catalogue::{ReadFormat, int_param, tokens, unexpected_reply};
use super::compact::SESSION_COMPACT;
use super::error::{SurfaceError, SurfaceErrorCode};
use super::exposure::Exposure;
use super::schema::{Prop, Schema, Ty};
use super::sessions::session_refused;
use super::spec::{
    ActOutcome, ActionSpec, BindCtx, Class, EventSpec, ReadOutcome, RenderCtx, ResourceSpec, Scope,
    Undo,
};
use crate::ipc::{Reply, Request};
use crate::ipc_session::{ContextView, SessionCall, SessionError, SessionReply};
use crate::ledger::{LedgerError, LedgerLimits, LedgerPatch, LedgerView, render_ledger};
use crate::{Event, SessionId};

pub const FEATURE: &str = super::sessions::FEATURE;
pub const SESSION_CONTEXT: &str = "session.context";
pub const SESSION_LEDGER: &str = "session.ledger";
pub const SESSION_LEDGER_PATCH: &str = "session.ledger.patch";
pub const SESSION_LEDGER_CHANGED: &str = "session.ledger.changed";
pub const COMPACT_AT_KEY: &str = "session.compact_at";
pub const DEFAULT_COMPACT_AT: u8 = 70;
pub const MIN_COMPACT_AT: u8 = 30;
pub const MAX_COMPACT_AT: u8 = 95;
pub const CONTEXT_TURNS: usize = 5;
pub const TEXT_CAP_BYTES: usize = 3_200;
pub const UNKNOWN_CONTEXT: &str = "unknown (this engine does not report context)";

const MORE_LINE_BYTES: usize = 160;
const ITEMS_PER_PATCH: u32 = 5;
const REV_MAX: i64 = i64::MAX;

pub const EXPOSE_CONTEXT: Exposure = Exposure::Resource(SESSION_CONTEXT);
pub const EXPOSE_LEDGER: Exposure = Exposure::Resource(SESSION_LEDGER);
pub const EXPOSE_PATCH: Exposure = Exposure::Action(SESSION_LEDGER_PATCH);

pub const LATER: &[&str] = &[];

const SESSION_OWN: Prop = Prop {
    name: "session",
    ty: Ty::Int {
        min: 1,
        max: i64::MAX,
    },
    required: false,
    help: "session id; default your own",
};

const fn text_prop(name: &'static str, max_len: u32, help: &'static str) -> Prop {
    Prop {
        name,
        ty: Ty::Str { max_len },
        required: false,
        help,
    }
}

const fn list_prop(name: &'static str, max_items: u32, help: &'static str) -> Prop {
    Prop {
        name,
        ty: Ty::StrList {
            max_items,
            max_len: LedgerLimits::ITEM as u32,
        },
        required: false,
        help,
    }
}

const PATCH_ERRORS: &[SurfaceErrorCode] = &[
    SurfaceErrorCode::BadInput,
    SurfaceErrorCode::NotAllowed,
    SurfaceErrorCode::NeedsGrant,
    SurfaceErrorCode::NotFound,
    SurfaceErrorCode::Stale,
];

pub static RESOURCES: [ResourceSpec; 2] = [
    ResourceSpec {
        id: SESSION_CONTEXT,
        feature: FEATURE,
        help: "context used, window, per-turn sizes, ledger and compaction state",
        scope: Scope::Session,
        params: Schema {
            props: &[SESSION_OWN],
        },
        fields: &[
            "session",
            "engine",
            "window",
            "used",
            "percent",
            "epoch",
            "turns",
            "ledger_rev",
            "compact_at_pct",
            "compact_pending",
        ],
        bind: bind_context,
        render: render_context,
    },
    ResourceSpec {
        id: SESSION_LEDGER,
        feature: FEATURE,
        help: "a session's ledger: goal, phase, next, decisions, questions, files",
        scope: Scope::Session,
        params: Schema {
            props: &[SESSION_OWN],
        },
        fields: &[
            "session",
            "rev",
            "updated_ms",
            "goal",
            "phase",
            "phase_reason",
            "next",
            "decisions",
            "questions",
            "files",
            "tried",
        ],
        bind: bind_ledger,
        render: render_ledger_read,
    },
];

pub static ACTIONS: [ActionSpec; 1] = [ActionSpec {
    id: SESSION_LEDGER_PATCH,
    feature: FEATURE,
    help: "update your ledger in a few words; phase changes need a reason",
    class: Class::Write,
    scope: Scope::Session,
    input: Schema {
        props: &[
            SESSION_OWN,
            Prop {
                name: "rev",
                ty: Ty::Int {
                    min: 0,
                    max: REV_MAX,
                },
                required: false,
                help: "the ledger rev you read; a newer ledger answers stale",
            },
            text_prop(
                "goal",
                LedgerLimits::GOAL as u32,
                "what this session is for",
            ),
            text_prop(
                "phase",
                LedgerLimits::PHASE as u32,
                "planning, implementing, testing…",
            ),
            text_prop(
                "reason",
                LedgerLimits::REASON as u32,
                "why the phase changed",
            ),
            text_prop("next", LedgerLimits::NEXT as u32, "the very next step"),
            list_prop("add_decisions", ITEMS_PER_PATCH, "decisions to add"),
            list_prop("add_questions", ITEMS_PER_PATCH, "open questions to add"),
            Prop {
                name: "resolve_questions",
                ty: Ty::IntList {
                    max_items: ITEMS_PER_PATCH,
                    min: 1,
                    max: LedgerLimits::QUESTIONS as i64,
                },
                required: false,
                help: "question numbers to remove, as the ledger lists them",
            },
            list_prop(
                "files",
                LedgerLimits::FILES as u32,
                "files in play; replaces the list",
            ),
            list_prop(
                "add_tried",
                ITEMS_PER_PATCH,
                "things tried that did not work",
            ),
        ],
    },
    output: "rev",
    example: r#"{"goal": "Fix the tab strip", "next": "write the failing test"}"#,
    errors: PATCH_ERRORS,
    undo: Undo::None,
    bind: bind_patch,
    render: render_patch,
    self_service: true,
    person: None,
}];

pub static EVENTS: [EventSpec; 1] = [EventSpec {
    topic: SESSION_LEDGER_CHANGED,
    feature: FEATURE,
    help: "a session's ledger changed",
    hub_kind: "ledger.changed",
    render: render_changed,
}];

fn refusal(code: SurfaceErrorCode, message: String, next: Option<String>) -> SurfaceError {
    SurfaceError {
        code,
        message,
        valid: Vec::new(),
        example: None,
        next,
    }
}

fn target_id(ctx: &BindCtx) -> Result<SessionId, SurfaceError> {
    ctx.session
        .as_ref()
        .map(|found| found.row.session.id)
        .or(ctx.caller)
        .ok_or_else(|| {
            refusal(
                SurfaceErrorCode::BadInput,
                "name the session: {\"session\": 42}".to_owned(),
                Some("forge_read(\"sessions\") lists this project's sessions".to_owned()),
            )
        })
}

fn bind_context(_params: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Session {
        call: SessionCall::Context {
            session: target_id(ctx)?,
        },
    })
}

fn bind_ledger(_params: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Session {
        call: SessionCall::Ledger {
            session: target_id(ctx)?,
        },
    })
}

fn text_of(input: &Value, name: &str) -> Option<String> {
    input.get(name).and_then(Value::as_str).map(str::to_owned)
}

fn texts_of(input: &Value, name: &str) -> Vec<String> {
    input
        .get(name)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn bind_patch(input: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    let session = target_id(ctx)?;
    if ctx.caller.is_some_and(|me| me != session) {
        return Err(refusal(
            SurfaceErrorCode::NotAllowed,
            format!(
                "session #{} is not yours; you can patch only your own ledger",
                session.0
            ),
            Some(format!(
                "forge_read(\"{SESSION_LEDGER}\", {{\"session\": {}}}) reads it",
                session.0
            )),
        ));
    }
    let patch = LedgerPatch {
        goal: text_of(input, "goal"),
        phase: text_of(input, "phase"),
        reason: text_of(input, "reason"),
        next: text_of(input, "next"),
        add_decisions: texts_of(input, "add_decisions"),
        add_questions: texts_of(input, "add_questions"),
        resolve_questions: input
            .get("resolve_questions")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|n| n.as_u64().and_then(|n| u32::try_from(n).ok()))
                    .collect()
            })
            .unwrap_or_default(),
        files: input
            .get("files")
            .is_some_and(Value::is_array)
            .then(|| texts_of(input, "files")),
        add_tried: texts_of(input, "add_tried"),
    };
    if patch == LedgerPatch::default() {
        return Err(refusal(
            SurfaceErrorCode::BadInput,
            "nothing to change".to_owned(),
            Some(format!(
                "forge_do(\"{SESSION_LEDGER_PATCH}\", {{\"goal\": \"…\", \"next\": \"…\"}})"
            )),
        ));
    }
    Ok(Request::Session {
        call: SessionCall::PatchLedger {
            session,
            rev: int_param(input, "rev").and_then(|n| u64::try_from(n).ok()),
            patch,
        },
    })
}

fn ledger_data(view: &LedgerView) -> Value {
    let mut ledger = view.ledger.clone();
    ledger.clamp();
    json!({
        "session": view.session.0,
        "rev": view.rev,
        "updated_ms": view.updated_ms,
        "goal": ledger.goal,
        "phase": ledger.phase,
        "phase_reason": ledger.phase_reason,
        "next": ledger.next,
        "decisions": ledger.decisions,
        "questions": ledger.questions,
        "files": ledger.files,
        "tried": ledger.tried,
    })
}

fn cap_lines(text: &str) -> (String, bool) {
    if text.len() <= TEXT_CAP_BYTES {
        return (text.to_owned(), false);
    }
    let mut out = String::new();
    for line in text.lines() {
        if out.len() + line.len() + 1 > TEXT_CAP_BYTES - MORE_LINE_BYTES {
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(line);
    }
    (out, true)
}

fn render_ledger_read(
    reply: Reply,
    params: &Value,
    ctx: &RenderCtx,
) -> Result<ReadOutcome, SurfaceError> {
    let found = match reply {
        Reply::Session {
            reply: SessionReply::Ledger(found),
        } => found,
        Reply::Session {
            reply: SessionReply::Refused(err),
        } => return Err(session_refused(err)),
        _ => return Err(unexpected_reply(SESSION_LEDGER)),
    };
    let Some(view) = found else {
        let text = format!(
            "ledger · none yet\nstart one: forge_do(\"{SESSION_LEDGER_PATCH}\", {{\"goal\": \"…\", \"next\": \"…\"}})"
        );
        return Ok(ReadOutcome {
            text: if ReadFormat::of(params) == ReadFormat::Json {
                json!({"ledger": null}).to_string()
            } else {
                text
            },
            data: json!({"ledger": null}),
            rev: ctx.rev,
            more: None,
        });
    };
    let full = render_ledger(&view, ctx.now_ms);
    let (mut text, cut) = cap_lines(&full);
    let more = cut.then(|| {
        format!(
            "forge_read(\"{SESSION_LEDGER}\", {})",
            json!({"session": view.session.0, "format": "json"})
        )
    });
    if let Some(more) = &more {
        text.push_str("\n… more: ");
        text.push_str(more);
    }
    let data = ledger_data(&view);
    if ReadFormat::of(params) == ReadFormat::Json {
        text = data.to_string();
    }
    Ok(ReadOutcome {
        text,
        data,
        rev: ctx.rev,
        more,
    })
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn patch_refused(err: SessionError) -> SurfaceError {
    match err {
        SessionError::Stale { current } => refusal(
            SurfaceErrorCode::Stale,
            format!("ledger is at rev {current}; read {SESSION_LEDGER} and patch again"),
            Some(format!("forge_read(\"{SESSION_LEDGER}\")")),
        ),
        SessionError::BadInput(why) if why == LedgerError::PhaseNeedsReason.to_string() => refusal(
            SurfaceErrorCode::BadInput,
            why,
            Some(format!(
                "forge_do(\"{SESSION_LEDGER_PATCH}\", {{\"phase\": \"testing\", \"reason\": \"why it changed\"}})"
            )),
        ),
        other => session_refused(other),
    }
}

fn render_patch(
    reply: Reply,
    _input: &Value,
    _ctx: &RenderCtx,
) -> Result<ActOutcome, SurfaceError> {
    let (view, dropped) = match reply {
        Reply::Session {
            reply: SessionReply::LedgerPatched { view, dropped },
        } => (view, dropped),
        Reply::Session {
            reply: SessionReply::Refused(err),
        } => return Err(patch_refused(err)),
        _ => return Err(unexpected_reply(SESSION_LEDGER_PATCH)),
    };
    let phase = if view.ledger.phase.is_empty() {
        "phase not set".to_owned()
    } else {
        format!("phase {}", view.ledger.phase)
    };
    let mut text = format!(
        "ledger #{} rev {} · {phase} · {}, {}",
        view.session.0,
        view.rev,
        plural(view.ledger.decisions.len(), "decision", "decisions"),
        plural(
            view.ledger.questions.len(),
            "open question",
            "open questions"
        ),
    );
    if dropped > 0 {
        text.push_str(&format!(" · {dropped} oldest dropped to fit"));
    }
    Ok(ActOutcome {
        text,
        data: json!({
            "session": view.session.0,
            "rev": view.rev,
            "dropped": dropped,
        }),
        undo: None,
    })
}

fn percent(used: u64, window: Option<u64>) -> Option<u64> {
    window
        .filter(|window| *window > 0)
        .map(|window| used.saturating_mul(100) / window)
}

fn render_context(
    reply: Reply,
    params: &Value,
    ctx: &RenderCtx,
) -> Result<ReadOutcome, SurfaceError> {
    let view = match reply {
        Reply::Session {
            reply: SessionReply::Context(view),
        } => view,
        Reply::Session {
            reply: SessionReply::Refused(err),
        } => return Err(session_refused(err)),
        _ => return Err(unexpected_reply(SESSION_CONTEXT)),
    };
    let pct = view.used.and_then(|used| percent(used, view.window));
    let mut text = context_text(&view, pct);
    let data = context_data(&view, pct);
    if ReadFormat::of(params) == ReadFormat::Json {
        text = data.to_string();
    }
    Ok(ReadOutcome {
        text,
        data,
        rev: ctx.rev,
        more: None,
    })
}

fn context_text(view: &ContextView, pct: Option<u64>) -> String {
    let window = view.window.map_or_else(
        || "window unknown".to_owned(),
        |w| format!("window {}", tokens(w)),
    );
    let mut lines = vec![format!(
        "context · session #{} · {} · {window}",
        view.session.0, view.engine
    )];
    let sized = view.turns.iter().rev().find(|turn| turn.context.is_some());
    lines.push(match (sized, view.used) {
        (Some(turn), Some(used)) => {
            let mut line = format!("last turn #{}: {} in context", turn.n, tokens(used));
            if let Some(pct) = pct {
                line.push_str(&format!(" ({pct}%)"));
            }
            if let Some(output) = turn.output {
                line.push_str(&format!(" · {} out", tokens(output)));
            }
            line
        }
        _ if view.turns.is_empty() => "no turns yet".to_owned(),
        _ => format!("context {UNKNOWN_CONTEXT}"),
    });
    let since = if view.epoch > 0 {
        format!("since compaction at turn {}", view.epoch)
    } else {
        "no compaction yet".to_owned()
    };
    let ledger = view
        .ledger_rev
        .map_or_else(|| "no ledger".to_owned(), |rev| format!("ledger rev {rev}"));
    lines.push(format!(
        "{since} · {ledger} · compaction pending: {}",
        if view.compact_pending { "yes" } else { "no" }
    ));
    let recent: Vec<String> = view
        .turns
        .iter()
        .rev()
        .filter_map(|turn| turn.context.map(|c| format!("#{} {}", turn.n, tokens(c))))
        .collect();
    if !recent.is_empty() {
        lines.push(format!("recent: {}", recent.join(" · ")));
    }
    let high = pct.is_some_and(|pct| pct >= u64::from(view.compact_at_pct));
    lines.push(format!(
        "compact at {}% (setting {COMPACT_AT_KEY}){}: forge_do(\"{SESSION_COMPACT}\", {{\"then\": \"…\"}})",
        view.compact_at_pct,
        if high { " · over it now" } else { "" },
    ));
    lines.join("\n")
}

fn context_data(view: &ContextView, pct: Option<u64>) -> Value {
    json!({
        "session": view.session.0,
        "engine": view.engine,
        "window": view.window,
        "used": view.used,
        "percent": pct,
        "epoch": view.epoch,
        "turns": view.turns.iter().map(|turn| json!({
            "n": turn.n,
            "context": turn.context,
            "input": turn.input,
            "output": turn.output,
        })).collect::<Vec<_>>(),
        "ledger_rev": view.ledger_rev,
        "compact_at_pct": view.compact_at_pct,
        "compact_pending": view.compact_pending,
    })
}

fn render_changed(event: &Event) -> Option<String> {
    let session = event.topic.as_str().strip_prefix("session:")?;
    let rev = event.payload.get("rev").and_then(Value::as_u64)?;
    Some(format!("session #{session} ledger rev {rev}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{SessionRow, SessionSettings, SessionStatus};
    use crate::ipc_session::ContextTurn;
    use crate::ledger::Ledger;
    use crate::surface::spec::TargetSession;
    use crate::{EventSeq, ProjectId, Session, Topic};

    const NOW: i64 = 1_800_000_000_000;

    fn ctx() -> RenderCtx {
        RenderCtx {
            now_ms: NOW,
            rev: 9900,
            only_project: Some(ProjectId(3)),
            caller: Some(SessionId(42)),
        }
    }

    fn view() -> LedgerView {
        LedgerView {
            session: SessionId(42),
            rev: 7,
            updated_ms: NOW - 180_000,
            ledger: Ledger {
                goal: "Make the terminal keep focus after Enter".into(),
                phase: "implementing".into(),
                phase_reason: Some("plan approved by the user".into()),
                next: "run cargo nextest -p forge-ui terminal".into(),
                decisions: vec!["keep focus in TerminalView::show, not in Shell".into()],
                questions: vec!["should Esc release focus?".into()],
                files: vec!["crates/forge-ui/src/ide/terminal_view.rs".into()],
                tried: vec!["request_focus in shell.rs - lost on tab switch".into()],
            },
        }
    }

    fn found(session: i64, caller: Option<i64>) -> BindCtx {
        let row = SessionRow {
            session: Session {
                id: SessionId(session),
                project: ProjectId(3),
                title: "t".into(),
                created_at_ms: 0,
            },
            status: SessionStatus::Idle,
            last_active_ms: 0,
            checkpoint: None,
            settings: SessionSettings::default(),
        };
        BindCtx {
            project: ProjectId(3),
            root: std::path::PathBuf::new(),
            caller: caller.map(SessionId),
            session: Some(TargetSession {
                row,
                running_turn: None,
                is_head: false,
            }),
        }
    }

    fn context_view(turns: Vec<ContextTurn>, window: Option<u64>) -> ContextView {
        ContextView {
            session: SessionId(42),
            engine: "claude opus".into(),
            window,
            used: turns.iter().rev().find_map(|turn| turn.context),
            epoch: 5,
            turns,
            ledger_rev: Some(7),
            compact_at_pct: 70,
            compact_pending: false,
        }
    }

    fn turn(n: u32, context: Option<u64>, output: Option<u64>) -> ContextTurn {
        ContextTurn {
            n,
            context,
            input: None,
            output,
        }
    }

    fn read(resource: usize, reply: SessionReply, params: &Value) -> String {
        match (RESOURCES[resource].render)(Reply::Session { reply }, params, &ctx()) {
            Ok(out) => out.text,
            Err(err) => err.to_text(),
        }
    }

    #[test]
    fn ledger_entries_bind_to_the_typed_session_calls() {
        let own = BindCtx {
            caller: Some(SessionId(42)),
            ..BindCtx::project(ProjectId(3))
        };
        assert_eq!(
            (RESOURCES[1].bind)(&json!({}), &own),
            Ok(Request::Session {
                call: SessionCall::Ledger {
                    session: SessionId(42)
                }
            })
        );
        assert_eq!(
            (RESOURCES[0].bind)(&json!({}), &found(9, Some(42))),
            Ok(Request::Session {
                call: SessionCall::Context {
                    session: SessionId(9)
                }
            })
        );
        let bound = (ACTIONS[0].bind)(
            &json!({"rev": 7, "phase": "testing", "reason": "fix done", "resolve_questions": [1], "files": []}),
            &found(42, Some(42)),
        );
        assert_eq!(
            bound,
            Ok(Request::Session {
                call: SessionCall::PatchLedger {
                    session: SessionId(42),
                    rev: Some(7),
                    patch: LedgerPatch {
                        phase: Some("testing".into()),
                        reason: Some("fix done".into()),
                        resolve_questions: vec![1],
                        files: Some(Vec::new()),
                        ..LedgerPatch::default()
                    },
                }
            })
        );
    }

    #[test]
    fn patch_binds_only_to_the_callers_own_session_and_not_to_nothing() {
        let other = (ACTIONS[0].bind)(&json!({"goal": "x"}), &found(9, Some(42)));
        assert_eq!(other.unwrap_err().code, SurfaceErrorCode::NotAllowed);
        let person = (ACTIONS[0].bind)(&json!({"goal": "x"}), &found(9, None));
        assert!(person.is_ok());
        let empty = (ACTIONS[0].bind)(&json!({"rev": 3}), &found(42, Some(42)));
        assert_eq!(empty.unwrap_err().code, SurfaceErrorCode::BadInput);
        let unnamed = (ACTIONS[0].bind)(&json!({"goal": "x"}), &BindCtx::project(ProjectId(3)));
        assert_eq!(unnamed.unwrap_err().code, SurfaceErrorCode::BadInput);
    }

    #[test]
    fn ledger_and_patch_render() {
        let mut long = view();
        long.ledger.decisions = (0..30)
            .map(|n| format!("decision {n} {}", "x".repeat(150)))
            .collect();
        let capped = (RESOURCES[1].render)(
            Reply::Session {
                reply: SessionReply::Ledger(Some(long)),
            },
            &json!({}),
            &ctx(),
        )
        .unwrap();
        assert!(capped.text.len() <= TEXT_CAP_BYTES, "{}", capped.text.len());
        assert!(capped.more.is_some());
        assert!(
            capped
                .text
                .contains("… more: forge_read(\"session.ledger\"")
        );
        assert_eq!(capped.data["decisions"].as_array().map(Vec::len), Some(30));

        let patched = (ACTIONS[0].render)(
            Reply::Session {
                reply: SessionReply::LedgerPatched {
                    view: view(),
                    dropped: 2,
                },
            },
            &json!({}),
            &ctx(),
        )
        .unwrap();
        let texts = [
            read(1, SessionReply::Ledger(Some(view())), &json!({})),
            read(1, SessionReply::Ledger(None), &json!({})),
            patched.text,
            read(
                1,
                SessionReply::Ledger(Some(view())),
                &json!({"format": "json"}),
            ),
        ];
        insta::assert_snapshot!(texts.join("\n---\n"));
    }

    #[test]
    fn patch_refusals_teach() {
        let refuse = |err: SessionError| {
            (ACTIONS[0].render)(
                Reply::Session {
                    reply: SessionReply::Refused(err),
                },
                &json!({}),
                &ctx(),
            )
            .unwrap_err()
            .to_text()
        };
        let texts = [
            refuse(SessionError::Stale { current: 9 }),
            refuse(SessionError::BadInput(
                LedgerError::PhaseNeedsReason.to_string(),
            )),
            refuse(SessionError::BadInput(
                LedgerError::QuestionNotFound(4).to_string(),
            )),
            refuse(SessionError::NotFound),
        ];
        insta::assert_snapshot!(texts.join("\n---\n"));
    }

    #[test]
    fn context_renders_known_unknown_and_empty() {
        let known = context_view(
            vec![
                turn(5, Some(31_000), Some(900)),
                turn(6, Some(70_000), Some(1_200)),
                turn(7, Some(96_000), Some(2_000)),
                turn(8, Some(120_000), Some(2_500)),
                turn(9, Some(141_000), Some(3_200)),
            ],
            Some(200_000),
        );
        let unknown = ContextView {
            window: None,
            epoch: 0,
            ledger_rev: None,
            ..context_view(vec![turn(1, None, Some(10)), turn(2, None, None)], None)
        };
        let empty = ContextView {
            epoch: 0,
            ..context_view(Vec::new(), Some(200_000))
        };
        let texts = [
            read(0, SessionReply::Context(known), &json!({})),
            read(0, SessionReply::Context(unknown), &json!({})),
            read(0, SessionReply::Context(empty), &json!({})),
        ];
        assert!(texts[1].contains(UNKNOWN_CONTEXT), "{}", texts[1]);
        insta::assert_snapshot!(texts.join("\n---\n"));
    }

    #[test]
    fn changed_event_renders_one_line() {
        let event = Event {
            seq: EventSeq(1),
            at_ms: 0,
            topic: Topic::session(SessionId(42)),
            kind: "ledger.changed".into(),
            payload: json!({"session": 42, "rev": 8}),
        };
        assert_eq!(
            render_changed(&event).as_deref(),
            Some("session #42 ledger rev 8")
        );
        assert_eq!(EVENTS[0].hub_kind, event.kind);
    }
}
