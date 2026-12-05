use serde_json::{Value, json};

use super::catalogue::{ReadFormat, age, cut, input_project, unexpected_reply};
use super::error::{SurfaceError, SurfaceErrorCode};
use super::exposure::Exposure;
use super::schema::{Prop, Schema, Ty};
use super::spec::{
    ActOutcome, ActionSpec, BindCtx, Class, EventSpec, ReadOutcome, RenderCtx, ResourceSpec, Scope,
    Undo,
};
use crate::index::{IndexCall, IndexError, IndexKind, IndexPhase, IndexReply};
use crate::ipc::{Reply, Request};
use crate::{Event, ProjectId};

pub const FEATURE: &str = "index";
pub const INDEX_STATUS: &str = "index.status";
pub const INDEX_REFRESH: &str = "index.refresh";
pub const INDEX_PHASE: &str = "index.phase";

pub const EXPOSE_STATUS: Exposure = Exposure::Resource(INDEX_STATUS);
pub const EXPOSE_REFRESH: Exposure = Exposure::Action(INDEX_REFRESH);

pub const LATER: &[&str] = &[];

const INSTALL_HINT: &str = "a person installs the code index in Settings > Code index; nothing is downloaded until they do";

pub static RESOURCES: [ResourceSpec; 1] = [ResourceSpec {
    id: INDEX_STATUS,
    feature: FEATURE,
    help: "code index state for this project",
    scope: Scope::Project,
    params: Schema {
        props: &[Prop {
            name: "project",
            ty: Ty::Int {
                min: i64::MIN,
                max: i64::MAX,
            },
            required: false,
            help: "project id; default this project",
        }],
    },
    fields: &["backend", "version", "auto", "project", "phase"],
    bind: bind_status,
    render: render_status,
}];

pub static ACTIONS: [ActionSpec; 1] = [ActionSpec {
    id: INDEX_REFRESH,
    feature: FEATURE,
    help: "sync the code index now",
    class: Class::Write,
    scope: Scope::Project,
    input: Schema {
        props: &[Prop {
            name: "full",
            ty: Ty::Bool,
            required: false,
            help: "rebuild instead of an incremental sync",
        }],
    },
    output: "started",
    example: "{}",
    errors: &[
        SurfaceErrorCode::BadInput,
        SurfaceErrorCode::NotAllowed,
        SurfaceErrorCode::NeedsGrant,
        SurfaceErrorCode::Unavailable,
        SurfaceErrorCode::Busy,
    ],
    undo: Undo::None,
    bind: bind_refresh,
    render: render_refresh,
    self_service: false,
    person: None,
}];

pub static EVENTS: [EventSpec; 1] = [EventSpec {
    topic: INDEX_PHASE,
    feature: FEATURE,
    help: "the code index of this project changed phase",
    hub_kind: "index.phase",
    render: render_phase_event,
}];

fn bind_status(_params: &Value, _ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Index {
        cap: None,
        call: IndexCall::Status,
    })
}

fn bind_refresh(input: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Index {
        cap: None,
        call: IndexCall::Refresh {
            project: ctx.project,
            full: input.get("full").and_then(Value::as_bool).unwrap_or(false),
        },
    })
}

fn phase_text(phase: &IndexPhase, now_ms: i64) -> String {
    match phase {
        IndexPhase::NotInstalled => format!("not installed · {INSTALL_HINT}"),
        IndexPhase::Off => "off · auto-index is off; index.refresh still syncs it".to_owned(),
        IndexPhase::Queued => "queued".to_owned(),
        IndexPhase::Building { pct: Some(pct) } => format!("building · {pct}%"),
        IndexPhase::Building { pct: None } => "building".to_owned(),
        IndexPhase::Ready {
            files,
            symbols,
            synced_ms,
        } => format!(
            "ready · {files} files · {symbols} symbols · synced {} ago",
            age(now_ms, *synced_ms)
        ),
        IndexPhase::Syncing { files } => format!("syncing · {files} files"),
        IndexPhase::Stale { since_ms } => {
            format!("stale · changes since {} ago", age(now_ms, *since_ms))
        }
        IndexPhase::Failed { message } => format!("failed · {}", cut(message, 160)),
    }
}

fn backend_text(backend: IndexKind, version: Option<&str>) -> String {
    match (backend, version) {
        (IndexKind::None, _) => "no backend".to_owned(),
        (IndexKind::CodeGraph, Some(version)) => format!("codegraph {version}"),
        (IndexKind::CodeGraph, None) => "codegraph".to_owned(),
    }
}

fn index_error(err: IndexError) -> SurfaceError {
    let (code, message, next) = match err {
        IndexError::NotInstalled => (
            SurfaceErrorCode::Unavailable,
            "the code index is not installed".to_owned(),
            Some(INSTALL_HINT.to_owned()),
        ),
        IndexError::Building => (
            SurfaceErrorCode::Busy,
            "the index is being built".to_owned(),
            Some("wait for index.phase, then read index.status".to_owned()),
        ),
        IndexError::Busy => (
            SurfaceErrorCode::Busy,
            "the index service is busy".to_owned(),
            Some("try again in a moment".to_owned()),
        ),
        IndexError::Refused(text) => (SurfaceErrorCode::NotAllowed, text, None),
        IndexError::Backend(text) => (SurfaceErrorCode::Unavailable, cut(&text, 200), None),
        IndexError::Io { message, .. } => (SurfaceErrorCode::Unavailable, cut(&message, 200), None),
    };
    SurfaceError {
        code,
        message,
        valid: Vec::new(),
        example: None,
        next,
    }
}

fn render_status(
    reply: Reply,
    params: &Value,
    ctx: &RenderCtx,
) -> Result<ReadOutcome, SurfaceError> {
    let Reply::Index { reply } = reply else {
        return Err(unexpected_reply(INDEX_STATUS));
    };
    let view = match reply.result.map_err(index_error)? {
        IndexReply::View { view } => view,
        IndexReply::Plan { .. }
        | IndexReply::Installed { .. }
        | IndexReply::Explored { .. }
        | IndexReply::Ok => return Err(unexpected_reply(INDEX_STATUS)),
    };
    let only: Option<ProjectId> = input_project(params).or(ctx.only_project);
    let mut rows: Vec<&(ProjectId, IndexPhase)> = view
        .projects
        .iter()
        .filter(|(project, _)| only.is_none_or(|only| *project == only))
        .collect();
    rows.sort_by_key(|(project, _)| *project);
    let mut text = format!(
        "{INDEX_STATUS} · {} · auto {} · rev {}",
        backend_text(view.backend, view.version.as_deref()),
        if view.auto { "on" } else { "off" },
        ctx.rev
    );
    for (project, phase) in &rows {
        text.push_str(&format!(
            "\nproject {}: {}",
            project.0,
            phase_text(phase, ctx.now_ms)
        ));
    }
    if rows.is_empty() {
        text.push_str("\nno project of yours is registered with the index yet");
    }
    let data = json!({
        "backend": view.backend,
        "version": view.version,
        "auto": view.auto,
        "rows": rows
            .iter()
            .map(|(project, phase)| json!({"project": project.0, "phase": phase}))
            .collect::<Vec<_>>(),
    });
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

fn render_refresh(
    reply: Reply,
    _input: &Value,
    _ctx: &RenderCtx,
) -> Result<ActOutcome, SurfaceError> {
    let Reply::Index { reply } = reply else {
        return Err(unexpected_reply(INDEX_REFRESH));
    };
    match reply.result.map_err(index_error)? {
        IndexReply::Ok => Ok(ActOutcome {
            text: "index refresh queued; follow it with forge_wait([\"index.phase\"]) or forge_read(\"index.status\")".to_owned(),
            data: json!({"started": true}),
            undo: None,
        }),
        IndexReply::View { .. }
        | IndexReply::Plan { .. }
        | IndexReply::Installed { .. }
        | IndexReply::Explored { .. } => Err(unexpected_reply(INDEX_REFRESH)),
    }
}

fn render_phase_event(event: &Event) -> Option<String> {
    let project = event.payload.get("project")?.as_i64()?;
    let phase = event.payload.get("phase")?.get("phase")?.as_str()?;
    Some(format!("index · project {project} · {phase}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::IndexView;
    use crate::ipc_index::IndexResponse;
    use crate::{EventSeq, Topic};

    const NOW: i64 = 1_800_000_000_000;

    fn ctx(only_project: Option<ProjectId>) -> RenderCtx {
        RenderCtx {
            now_ms: NOW,
            rev: 9900,
            only_project,
            caller: None,
        }
    }

    fn view(backend: IndexKind, projects: Vec<(ProjectId, IndexPhase)>) -> Reply {
        Reply::Index {
            reply: IndexResponse {
                result: Ok(IndexReply::View {
                    view: IndexView {
                        backend,
                        version: Some("1.6.7".into()),
                        auto: true,
                        projects,
                    },
                }),
            },
        }
    }

    fn failed(err: IndexError) -> Reply {
        Reply::Index {
            reply: IndexResponse { result: Err(err) },
        }
    }

    fn text(out: Result<ReadOutcome, SurfaceError>) -> String {
        out.map(|o| o.text).unwrap_or_else(|e| e.to_text())
    }

    #[test]
    fn index_binds_to_typed_index_calls() {
        let ctx = BindCtx::project(ProjectId(3));
        assert_eq!(
            (RESOURCES[0].bind)(&json!({}), &ctx),
            Ok(Request::Index {
                cap: None,
                call: IndexCall::Status
            })
        );
        assert_eq!(
            (ACTIONS[0].bind)(&json!({"full": true}), &ctx),
            Ok(Request::Index {
                cap: None,
                call: IndexCall::Refresh {
                    project: ProjectId(3),
                    full: true
                }
            })
        );
        assert_eq!(
            (ACTIONS[0].bind)(&Value::Null, &ctx),
            Ok(Request::Index {
                cap: None,
                call: IndexCall::Refresh {
                    project: ProjectId(3),
                    full: false
                }
            })
        );
    }

    #[test]
    fn index_status_renders_phases_for_the_callers_project_only() {
        let projects = vec![
            (
                ProjectId(5),
                IndexPhase::Failed {
                    message: "boom".into(),
                },
            ),
            (
                ProjectId(3),
                IndexPhase::Ready {
                    files: 1204,
                    symbols: 18900,
                    synced_ms: NOW - 180_000,
                },
            ),
        ];
        let render = RESOURCES[0].render;
        let own = text(render(
            view(IndexKind::CodeGraph, projects.clone()),
            &Value::Null,
            &ctx(Some(ProjectId(3))),
        ));
        let all = text(render(
            view(IndexKind::CodeGraph, projects.clone()),
            &Value::Null,
            &ctx(None),
        ));
        let none = text(render(
            view(
                IndexKind::None,
                vec![(ProjectId(3), IndexPhase::NotInstalled)],
            ),
            &Value::Null,
            &ctx(Some(ProjectId(3))),
        ));
        let json_page = text(render(
            view(IndexKind::CodeGraph, projects),
            &json!({"format": "json"}),
            &ctx(Some(ProjectId(3))),
        ));
        assert!(!own.contains("project 5"), "{own}");
        insta::assert_snapshot!([own, all, none, json_page].join("\n---\n"));
    }

    #[test]
    fn index_refresh_renders_and_teaches_when_not_installed() {
        let render = |reply: Reply, ctx: &RenderCtx| (ACTIONS[0].render)(reply, &json!({}), ctx);
        let started = render(
            Reply::Index {
                reply: IndexResponse {
                    result: Ok(IndexReply::Ok),
                },
            },
            &ctx(None),
        );
        let missing = render(failed(IndexError::NotInstalled), &ctx(None));
        assert_eq!(
            missing.as_ref().map_err(|e| e.code),
            Err(SurfaceErrorCode::Unavailable)
        );
        let building = render(failed(IndexError::Building), &ctx(None));
        let wrong = render(Reply::Pong, &ctx(None));
        assert_eq!(wrong.map_err(|e| e.code), Err(SurfaceErrorCode::Internal));
        let lines: Vec<String> = [started, missing, building]
            .into_iter()
            .map(|r| r.map(|o| o.text).unwrap_or_else(|e| e.to_text()))
            .collect();
        insta::assert_snapshot!(lines.join("\n---\n"));
    }

    #[test]
    fn index_phase_event_renders_ids_and_phase_only() {
        let mut event = Event {
            seq: EventSeq(1),
            at_ms: NOW,
            topic: Topic::project(ProjectId(3)),
            kind: "index.phase".into(),
            payload: json!({
                "project": 3,
                "phase": IndexPhase::Failed { message: "secret path".into() },
            }),
        };
        assert_eq!(
            render_phase_event(&event).as_deref(),
            Some("index · project 3 · failed")
        );
        event.payload = json!({"nope": 1});
        assert_eq!(render_phase_event(&event), None);
    }
}
