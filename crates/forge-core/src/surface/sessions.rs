use serde_json::{Map, Value, json};

use super::catalogue::{
    ReadFormat, age, cut, input_project, int_param, snake, tokens, unexpected_reply,
};
use super::error::{SurfaceError, SurfaceErrorCode};
use super::exposure::Exposure;
use super::schema::{Prop, Schema, Ty};
use super::spec::{
    ActOutcome, ActionSpec, BindCtx, Class, EventSpec, ReadOutcome, RenderCtx, ResourceSpec, Scope,
    Undo,
};
use crate::agent::{AgentEvent, SessionRow};
use crate::engine::TurnEnd;
use crate::ipc::{Reply, Request};
use crate::{Event, ProjectId};

pub const FEATURE: &str = "sessions";
pub const SESSIONS: &str = "sessions";
pub const SESSION_CREATE: &str = "session.create";
pub const SESSION_TURN_ENDED: &str = "session.turn.ended";
pub const SESSION_TRANSCRIPT: &str = "session.transcript";
pub const SESSION_UPDATE: &str = "session.update";
pub const SESSION_DELETE: &str = "session.delete";
pub const SESSION_SEND: &str = "session.send";
pub const SESSION_INTERRUPT: &str = "session.interrupt";
pub const SESSION_REWIND: &str = "session.rewind";

pub const EXPOSE_LIST: Exposure = Exposure::Resource(SESSIONS);
pub const EXPOSE_CREATE: Exposure = Exposure::Action(SESSION_CREATE);
pub const EXPOSE_TRANSCRIPT: Exposure = Exposure::LaterResource(SESSION_TRANSCRIPT);
pub const EXPOSE_UPDATE: Exposure = Exposure::LaterAction(SESSION_UPDATE);
pub const EXPOSE_DELETE: Exposure = Exposure::LaterAction(SESSION_DELETE);
pub const EXPOSE_SEND: Exposure = Exposure::LaterAction(SESSION_SEND);
pub const EXPOSE_INTERRUPT: Exposure = Exposure::LaterAction(SESSION_INTERRUPT);
pub const EXPOSE_REWIND: Exposure = Exposure::LaterAction(SESSION_REWIND);

pub const LATER: &[&str] = &[
    SESSION_TRANSCRIPT,
    SESSION_UPDATE,
    SESSION_DELETE,
    SESSION_SEND,
    SESSION_INTERRUPT,
    SESSION_REWIND,
];

pub const DEFAULT_LIMIT: usize = 20;
pub const TEXT_CAP_BYTES: usize = 3_200;
pub const TITLE_CHARS: usize = 60;
const MORE_LINE_BYTES: usize = 128;

pub(crate) const PROJECT: Prop = Prop {
    name: "project",
    ty: Ty::Int {
        min: i64::MIN,
        max: i64::MAX,
    },
    required: false,
    help: "project id; default this project",
};

pub static RESOURCES: [ResourceSpec; 1] = [ResourceSpec {
    id: SESSIONS,
    feature: FEATURE,
    help: "sessions in this project, newest first",
    scope: Scope::Project,
    params: Schema {
        props: &[
            Prop {
                name: "limit",
                ty: Ty::Int { min: 1, max: 100 },
                required: false,
                help: "rows to return, default 20",
            },
            Prop {
                name: "after",
                ty: Ty::Int {
                    min: i64::MIN,
                    max: i64::MAX,
                },
                required: false,
                help: "only sessions older than this id",
            },
            PROJECT,
        ],
    },
    fields: &["id", "status", "title", "engine", "model", "last_active_ms"],
    bind: bind_sessions,
    render: render_sessions,
}];

pub static ACTIONS: [ActionSpec; 1] = [ActionSpec {
    id: SESSION_CREATE,
    feature: FEATURE,
    help: "start an empty session in this project",
    class: Class::Write,
    scope: Scope::Project,
    input: Schema { props: &[PROJECT] },
    output: "session id",
    example: "{}",
    errors: &[
        SurfaceErrorCode::BadInput,
        SurfaceErrorCode::NotAllowed,
        SurfaceErrorCode::NeedsGrant,
        SurfaceErrorCode::NotFound,
    ],
    undo: Undo::None,
    bind: bind_session_create,
    render: render_session_create,
    self_service: false,
    person: None,
}];

pub static EVENTS: [EventSpec; 1] = [EventSpec {
    topic: SESSION_TURN_ENDED,
    feature: FEATURE,
    help: "a turn in this project ended",
    hub_kind: "turn.ended",
    render: render_turn_ended,
}];

fn target(input: &Value, ctx: &BindCtx) -> ProjectId {
    input_project(input).unwrap_or(ctx.project)
}

fn bind_sessions(params: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::ListSessions {
        project: target(params, ctx),
    })
}

fn bind_session_create(input: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::CreateSession {
        project: target(input, ctx),
    })
}

fn engine_and_model(row: &SessionRow) -> (String, String) {
    let engine = row
        .settings
        .agent()
        .map_or_else(|| snake(&row.settings.engine), |a| a.as_str().to_owned());
    let model = row
        .settings
        .model
        .as_ref()
        .map_or_else(|| "default".to_owned(), |m| m.as_str().to_owned());
    (engine, model)
}

fn session_line(row: &SessionRow, now_ms: i64) -> String {
    let (engine, model) = engine_and_model(row);
    format!(
        "#{} {} \"{}\" {engine} {model} · {}",
        row.session.id.0,
        snake(&row.status),
        cut(&row.session.title, TITLE_CHARS),
        age(now_ms, row.last_active_ms),
    )
}

fn session_data(row: &SessionRow) -> Value {
    let (engine, model) = engine_and_model(row);
    json!({
        "id": row.session.id.0,
        "status": snake(&row.status),
        "title": row.session.title,
        "engine": engine,
        "model": model,
        "last_active_ms": row.last_active_ms,
    })
}

fn render_sessions(
    reply: Reply,
    params: &Value,
    ctx: &RenderCtx,
) -> Result<ReadOutcome, SurfaceError> {
    let Reply::Sessions { mut sessions } = reply else {
        return Err(unexpected_reply(SESSIONS));
    };
    let project = input_project(params)
        .or(ctx.only_project)
        .or_else(|| sessions.first().map(|row| row.session.project));
    let limit = int_param(params, "limit")
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(DEFAULT_LIMIT);
    let total = sessions.len();
    if let Some(after) = int_param(params, "after") {
        sessions.retain(|row| row.session.id.0 < after);
    }
    sessions.sort_by_key(|row| std::cmp::Reverse(row.session.id));

    let mut text = match project {
        Some(project) => format!(
            "{SESSIONS} · project {} · {total} total · rev {}",
            project.0, ctx.rev
        ),
        None => format!("{SESSIONS} · {total} total · rev {}", ctx.rev),
    };
    let mut rows = Vec::new();
    for row in sessions.iter().take(limit) {
        let line = session_line(row, ctx.now_ms);
        if text.len() + 1 + line.len() > TEXT_CAP_BYTES - MORE_LINE_BYTES {
            break;
        }
        text.push('\n');
        text.push_str(&line);
        rows.push(row);
    }
    let more = match rows.last() {
        Some(last) if rows.len() < sessions.len() => {
            let mut next = Map::new();
            next.insert("after".to_owned(), json!(last.session.id.0));
            if let Some(project) = input_project(params) {
                next.insert("project".to_owned(), json!(project.0));
            }
            Some(format!(
                "forge_read(\"{SESSIONS}\", {})",
                Value::Object(next)
            ))
        }
        Some(_) | None => None,
    };
    if let Some(more) = &more {
        text.push_str("\n… more: ");
        text.push_str(more);
    }
    let data = json!({
        "project": project.map(|p| p.0),
        "total": total,
        "rows": rows.iter().map(|row| session_data(row)).collect::<Vec<_>>(),
    });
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

fn render_session_create(reply: Reply, _ctx: &RenderCtx) -> Result<ActOutcome, SurfaceError> {
    let Reply::SessionCreated { session } = reply else {
        return Err(unexpected_reply(SESSION_CREATE));
    };
    let (engine, model) = engine_and_model(&session);
    Ok(ActOutcome {
        text: format!(
            "created session #{} in project {} ({}, {engine} {model})",
            session.session.id.0,
            session.session.project.0,
            snake(&session.status),
        ),
        data: json!({
            "session": session.session.id.0,
            "project": session.session.project.0,
        }),
        undo: None,
    })
}

fn render_turn_ended(event: &Event) -> Option<String> {
    let session = event.topic.as_str().strip_prefix("session:")?;
    let AgentEvent::TurnEnded { turn, end, usage } =
        serde_json::from_value::<AgentEvent>(event.payload.clone()).ok()?
    else {
        return None;
    };
    let end = match end {
        TurnEnd::Completed { .. } => "completed".to_owned(),
        TurnEnd::Interrupted => "interrupted".to_owned(),
        TurnEnd::TimedOut { kind } => format!("timed out ({})", snake(&kind)),
        TurnEnd::Failed { kind } => format!("failed ({})", snake(&kind)),
    };
    let mut line = format!("session #{session} turn #{} ended · {end}", turn.0);
    if let (Some(input), Some(output)) = (usage.input_tokens, usage.output_tokens) {
        line.push_str(&format!(" · {} in / {} out", tokens(input), tokens(output)));
    }
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{SessionSettings, SessionStatus, TurnId};
    use crate::engine::{EngineErrorKind, TokenUsage};
    use crate::{EventSeq, Session, SessionId, Topic};

    const NOW: i64 = 1_800_000_000_000;

    fn row(id: i64, status: SessionStatus, title: &str, idle_ms: i64) -> SessionRow {
        SessionRow {
            session: Session {
                id: SessionId(id),
                project: ProjectId(3),
                title: title.into(),
                created_at_ms: NOW - 10_000_000,
            },
            status,
            last_active_ms: NOW - idle_ms,
            checkpoint: None,
            settings: SessionSettings::default(),
        }
    }

    fn ctx() -> RenderCtx {
        RenderCtx {
            now_ms: NOW,
            rev: 9812,
            only_project: Some(ProjectId(3)),
            caller: None,
        }
    }

    #[test]
    fn session_create_binds_to_create_session_with_caller_project() {
        let ctx = BindCtx::project(ProjectId(3));
        let bind = ACTIONS[0].bind;
        assert_eq!(
            bind(&json!({}), &ctx),
            Ok(Request::CreateSession {
                project: ProjectId(3)
            })
        );
        assert_eq!(
            bind(&Value::Null, &ctx),
            Ok(Request::CreateSession {
                project: ProjectId(3)
            })
        );
        assert_eq!(
            bind(&json!({"project": 5}), &ctx),
            Ok(Request::CreateSession {
                project: ProjectId(5)
            })
        );
        assert_eq!(
            (RESOURCES[0].bind)(&json!({"limit": 2}), &ctx),
            Ok(Request::ListSessions {
                project: ProjectId(3)
            })
        );
    }

    #[test]
    fn sessions_render_compact_rows() {
        let sessions: Vec<SessionRow> = (30..=42)
            .map(|id| row(id, SessionStatus::Idle, &format!("Task {id}"), 120_000))
            .chain([row(
                43,
                SessionStatus::Running,
                "A very long title that keeps going well past the sixty character cut",
                3_700_000,
            )])
            .collect();
        let render = RESOURCES[0].render;
        let page = render(
            Reply::Sessions {
                sessions: sessions.clone(),
            },
            &json!({"limit": 3}),
            &ctx(),
        );
        let next = render(
            Reply::Sessions {
                sessions: sessions.clone(),
            },
            &json!({"limit": 2, "after": 33}),
            &ctx(),
        );
        let json_page = render(
            Reply::Sessions { sessions },
            &json!({"limit": 1, "format": "json"}),
            &ctx(),
        );
        let texts: Vec<String> = [page, next, json_page]
            .into_iter()
            .map(|r| r.map(|o| o.text).unwrap_or_else(|e| e.to_text()))
            .collect();
        insta::assert_snapshot!(texts.join("\n---\n"));
    }

    #[test]
    fn sessions_text_stays_under_the_cap() {
        let long = "x".repeat(200);
        let sessions: Vec<SessionRow> = (1..=100)
            .map(|id| row(id, SessionStatus::Idle, &long, 0))
            .collect();
        let out =
            (RESOURCES[0].render)(Reply::Sessions { sessions }, &json!({"limit": 100}), &ctx());
        let Ok(out) = out else {
            panic!("render failed");
        };
        assert!(out.text.len() <= TEXT_CAP_BYTES, "{}", out.text.len());
        assert!(out.more.is_some());
    }

    #[test]
    fn session_create_renders_and_rejects_other_replies() {
        let out = (ACTIONS[0].render)(
            Reply::SessionCreated {
                session: row(43, SessionStatus::Idle, "", 0),
            },
            &ctx(),
        );
        assert_eq!(
            out.map(|o| o.text),
            Ok("created session #43 in project 3 (idle, claude default)".to_owned())
        );
        let wrong = (ACTIONS[0].render)(Reply::Pong, &ctx());
        assert_eq!(wrong.map_err(|e| e.code), Err(SurfaceErrorCode::Internal));
    }

    #[test]
    fn turn_ended_event_renders_ids_and_counts_only() {
        let ended = AgentEvent::TurnEnded {
            turn: TurnId(7),
            end: TurnEnd::Completed { exit_code: Some(0) },
            usage: TokenUsage {
                input_tokens: Some(12_345),
                output_tokens: Some(1_100),
                ..TokenUsage::default()
            },
        };
        let mut event = Event {
            seq: EventSeq(1),
            at_ms: NOW,
            topic: Topic::session(SessionId(43)),
            kind: "turn.ended".into(),
            payload: ended.to_new_event(SessionId(43)).payload,
        };
        assert_eq!(
            render_turn_ended(&event).as_deref(),
            Some("session #43 turn #7 ended · completed · 12.3k in / 1.1k out")
        );

        let failed = AgentEvent::TurnEnded {
            turn: TurnId(8),
            end: TurnEnd::Failed {
                kind: EngineErrorKind::Auth,
            },
            usage: TokenUsage::default(),
        };
        event.payload = failed.to_new_event(SessionId(43)).payload;
        let line = render_turn_ended(&event).unwrap_or_default();
        assert!(
            line.starts_with("session #43 turn #8 ended · failed ("),
            "{line}"
        );

        event.payload = AgentEvent::TurnStarted {
            turn: TurnId(9),
            n: 1,
            mode: crate::agent::AgentMode::Build,
            engine: crate::engine::EngineKind::Claude,
            model: None,
            effort: None,
            prompt: "secret prompt text".into(),
            attachments: Vec::new(),
            approves_plan: None,
            agent: None,
        }
        .to_new_event(SessionId(43))
        .payload;
        assert_eq!(render_turn_ended(&event), None);
    }
}
