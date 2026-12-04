use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use forge_core::hydra::{McpCap, McpScope};
use forge_core::ipc::{IpcError, IpcErrorCode, Reply, Request};
use forge_core::surface::catalogue::{input_project, validate_act, validate_read};
use forge_core::surface::{
    ActOutcome, BindCtx, Class, EventSpec, Exposure, ReadOutcome, RenderCtx, Schema,
    SchemaViolation, Scope, SurfaceError, SurfaceErrorCode, WaitOutcome, catalogue, exposure,
};
use forge_core::{Event, EventSeq, ProjectId, SessionId, Topic, now_ms};
use forge_store::StoreError;

use crate::hub::blocking;
use crate::server::{ConnectionState, Shared, handle_request};

pub(crate) const MAX_WAIT_S: u32 = 55;
const MAX_WAIT_LINES: usize = 20;

pub(crate) enum Caller {
    User,
    Agent { project: ProjectId, scope: McpScope },
}

struct Grant {
    project: ProjectId,
    only_project: Option<ProjectId>,
}

type ReplyFuture<'a> = Pin<Box<dyn Future<Output = Reply> + Send + 'a>>;

pub(crate) fn wait_budget(budget_s: u32) -> Duration {
    Duration::from_secs(u64::from(budget_s.min(MAX_WAIT_S)))
}

fn refuse(code: SurfaceErrorCode, message: impl Into<String>) -> SurfaceError {
    SurfaceError {
        code,
        message: message.into(),
        valid: Vec::new(),
        example: None,
        next: None,
    }
}

fn internal(err: &StoreError) -> SurfaceError {
    refuse(SurfaceErrorCode::Internal, err.to_string())
}

fn needs_grant(project: ProjectId) -> SurfaceError {
    refuse(
        SurfaceErrorCode::NeedsGrant,
        format!(
            "project {} is not this turn's project; the workspace grant is not set up yet; ask the user",
            project.0
        ),
    )
}

fn missing_project(id: &str, schema: &Schema, example: String) -> SurfaceError {
    let violation = SchemaViolation::Missing {
        field: "project".to_owned(),
    };
    SurfaceError::bad_input(id, &violation, schema, &example)
}

fn from_ipc(err: IpcError) -> SurfaceError {
    let code = match err.code {
        IpcErrorCode::NoSuchSession | IpcErrorCode::NoSuchHead => SurfaceErrorCode::NotFound,
        IpcErrorCode::SessionBusy => SurfaceErrorCode::Busy,
        IpcErrorCode::BadInput | IpcErrorCode::BadRequest => SurfaceErrorCode::BadInput,
        IpcErrorCode::HeadRefused => SurfaceErrorCode::NotAllowed,
        IpcErrorCode::NoEngine => SurfaceErrorCode::Unavailable,
        IpcErrorCode::BadToken
        | IpcErrorCode::BadProtocol
        | IpcErrorCode::HelloRequired
        | IpcErrorCode::FrameTooLarge
        | IpcErrorCode::Store
        | IpcErrorCode::PairError
        | IpcErrorCode::Internal => SurfaceErrorCode::Internal,
    };
    refuse(code, err.message)
}

pub(crate) async fn caller(shared: &Shared, cap: Option<&McpCap>) -> Result<Caller, SurfaceError> {
    let Some(cap) = cap else {
        return Ok(Caller::User);
    };
    let (session, scope) = shared.caps.session(cap).ok_or_else(|| {
        refuse(
            SurfaceErrorCode::NotAllowed,
            "unknown or expired capability; it ends with its turn",
        )
    })?;
    let row = blocking(&shared.store, move |s| s.session_row(session))
        .await
        .map_err(|err| internal(&err))?;
    Ok(Caller::Agent {
        project: row.session.project,
        scope,
    })
}

fn authorize(
    caller: &Caller,
    class: Class,
    scope: Scope,
    target: Option<ProjectId>,
    missing: impl FnOnce() -> SurfaceError,
) -> Result<Grant, SurfaceError> {
    match *caller {
        Caller::User => match (scope, target) {
            (_, Some(project)) => Ok(Grant {
                project,
                only_project: None,
            }),
            (Scope::App, None) => Ok(Grant {
                project: ProjectId(0),
                only_project: None,
            }),
            (Scope::Project | Scope::Site | Scope::Session, None) => Err(missing()),
        },
        Caller::Agent {
            project: own,
            scope: turn,
        } => {
            match class {
                Class::Admin => {
                    return Err(refuse(
                        SurfaceErrorCode::NotAllowed,
                        "only people can do this",
                    ));
                }
                Class::External | Class::Destructive => {
                    return Err(refuse(
                        SurfaceErrorCode::NeedsApproval,
                        "approvals are not built yet; ask the user to do it",
                    ));
                }
                Class::Read | Class::Write => {}
            }
            if let Some(other) = target.filter(|p| *p != own) {
                return Err(needs_grant(other));
            }
            if class == Class::Write && !turn.allows_build() {
                return Err(refuse(
                    SurfaceErrorCode::NotAllowed,
                    "Plan and Ask turns only read; ask the user to switch to Build",
                ));
            }
            Ok(Grant {
                project: own,
                only_project: Some(own),
            })
        }
    }
}

async fn run_typed(
    shared: &Shared,
    connection: &ConnectionState,
    typed: Request,
    expected: Exposure,
    id: &str,
) -> Result<Reply, SurfaceError> {
    if exposure(&typed) != expected {
        return Err(refuse(
            SurfaceErrorCode::Internal,
            format!("`{id}` bound to a request outside its catalogue entry"),
        ));
    }
    match handle_request(shared, connection, typed).await {
        Ok((reply, None)) => Ok(reply),
        Ok((_, Some(_))) => Err(refuse(
            SurfaceErrorCode::Internal,
            format!("`{id}` opened a stream"),
        )),
        Err(err) => Err(from_ipc(err)),
    }
}

async fn rev(shared: &Shared) -> u64 {
    blocking(&shared.store, |s| s.last_event_seq())
        .await
        .ok()
        .flatten()
        .map_or(0, |seq| seq.0)
}

pub(crate) fn act<'a>(
    shared: &'a Shared,
    connection: &'a ConnectionState,
    cap: Option<McpCap>,
    action: &'a str,
    input: serde_json::Value,
) -> ReplyFuture<'a> {
    Box::pin(async move {
        Reply::Act {
            result: act_outcome(shared, connection, cap.as_ref(), action, &input).await,
        }
    })
}

async fn act_outcome(
    shared: &Shared,
    connection: &ConnectionState,
    cap: Option<&McpCap>,
    action: &str,
    input: &serde_json::Value,
) -> Result<ActOutcome, SurfaceError> {
    let caller = caller(shared, cap).await?;
    let spec = catalogue().action(action)?;
    validate_act(spec, input)?;
    let grant = authorize(
        &caller,
        spec.class,
        spec.scope,
        input_project(input),
        || {
            missing_project(
                spec.id,
                &spec.input,
                format!("forge_do(\"{}\", {{\"project\": 1}})", spec.id),
            )
        },
    )?;
    let typed = (spec.bind)(
        input,
        &BindCtx {
            project: grant.project,
        },
    )?;
    let reply = run_typed(
        shared,
        connection,
        typed,
        Exposure::Action(spec.id),
        spec.id,
    )
    .await?;
    let ctx = RenderCtx {
        now_ms: now_ms(),
        rev: rev(shared).await,
        only_project: grant.only_project,
    };
    (spec.render)(reply, &ctx)
}

pub(crate) fn read<'a>(
    shared: &'a Shared,
    connection: &'a ConnectionState,
    cap: Option<McpCap>,
    resource: &'a str,
    params: serde_json::Value,
) -> ReplyFuture<'a> {
    Box::pin(async move {
        Reply::Read {
            result: read_outcome(shared, connection, cap.as_ref(), resource, &params).await,
        }
    })
}

async fn read_outcome(
    shared: &Shared,
    connection: &ConnectionState,
    cap: Option<&McpCap>,
    resource: &str,
    params: &serde_json::Value,
) -> Result<ReadOutcome, SurfaceError> {
    let caller = caller(shared, cap).await?;
    let spec = catalogue().resource(resource)?;
    validate_read(spec, params)?;
    let grant = authorize(
        &caller,
        Class::Read,
        spec.scope,
        input_project(params),
        || {
            missing_project(
                spec.id,
                &spec.params,
                format!("forge_read(\"{}\", {{\"project\": 1}})", spec.id),
            )
        },
    )?;
    let typed = (spec.bind)(
        params,
        &BindCtx {
            project: grant.project,
        },
    )?;
    let reply = run_typed(
        shared,
        connection,
        typed,
        Exposure::Resource(spec.id),
        spec.id,
    )
    .await?;
    let ctx = RenderCtx {
        now_ms: now_ms(),
        rev: rev(shared).await,
        only_project: grant.only_project,
    };
    (spec.render)(reply, params, &ctx)
}

pub(crate) async fn wait(
    shared: &Shared,
    cap: Option<McpCap>,
    topics: &[String],
    session: Option<SessionId>,
    budget_s: u32,
) -> Reply {
    Reply::Waited {
        result: wait_outcome(shared, cap.as_ref(), topics, session, budget_s).await,
    }
}

async fn session_project(shared: &Shared, session: SessionId) -> Option<ProjectId> {
    blocking(&shared.store, move |s| s.session_row(session))
        .await
        .ok()
        .map(|row| row.session.project)
}

fn topic_session(topic: &Topic) -> Option<SessionId> {
    topic
        .as_str()
        .strip_prefix("session:")?
        .parse()
        .ok()
        .map(SessionId)
}

async fn event_line(
    shared: &Shared,
    specs: &[&'static EventSpec],
    event: &Event,
    own: Option<ProjectId>,
    projects: &mut HashMap<SessionId, Option<ProjectId>>,
) -> Option<String> {
    let spec = specs.iter().find(|spec| spec.hub_kind == event.kind)?;
    if let Some(own) = own {
        let session = topic_session(&event.topic)?;
        let project = match projects.get(&session) {
            Some(project) => *project,
            None => {
                let project = session_project(shared, session).await;
                projects.insert(session, project);
                project
            }
        };
        if project != Some(own) {
            return None;
        }
    }
    (spec.render)(event)
}

async fn wait_outcome(
    shared: &Shared,
    cap: Option<&McpCap>,
    topics: &[String],
    session: Option<SessionId>,
    budget_s: u32,
) -> Result<WaitOutcome, SurfaceError> {
    let caller = caller(shared, cap).await?;
    let cat = catalogue();
    let specs: Vec<&'static EventSpec> = if topics.is_empty() {
        cat.events.clone()
    } else {
        topics
            .iter()
            .map(|topic| cat.event(topic))
            .collect::<Result<_, _>>()?
    };
    let own = match caller {
        Caller::User => None,
        Caller::Agent { project, .. } => Some(project),
    };
    if let Some(session) = session {
        let project = session_project(shared, session).await.ok_or_else(|| {
            refuse(
                SurfaceErrorCode::NotFound,
                format!("no session #{}", session.0),
            )
        })?;
        if own.is_some_and(|own| own != project) {
            return Err(needs_grant(project));
        }
    }
    let start: Option<EventSeq> = blocking(&shared.store, |s| s.last_event_seq())
        .await
        .map_err(|err| internal(&err))?;
    let mut rev = start.map_or(0, |seq| seq.0);
    let mut subscription = shared
        .hub
        .subscribe(start, session.map(Topic::session))
        .await
        .map_err(|err| internal(&err))?;
    let deadline = tokio::time::Instant::now() + wait_budget(budget_s);
    let mut projects = HashMap::new();
    let mut lines = Vec::new();
    while lines.len() < MAX_WAIT_LINES {
        let next = if lines.is_empty() {
            tokio::time::timeout_at(deadline, subscription.next()).await
        } else {
            tokio::time::timeout(Duration::ZERO, subscription.next()).await
        };
        let event = match next {
            Ok(Some(Ok(event))) => event,
            Ok(Some(Err(err))) => return Err(internal(&err)),
            Ok(None) | Err(_) => break,
        };
        rev = event.seq.0;
        if let Some(line) = event_line(shared, &specs, &event, own, &mut projects).await {
            lines.push(line);
        }
    }
    Ok(WaitOutcome {
        timed_out: lines.is_empty(),
        lines,
        rev,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(build: bool) -> Caller {
        Caller::Agent {
            project: ProjectId(3),
            scope: McpScope::heads_and_index().with_build(build),
        }
    }

    fn code(result: Result<Grant, SurfaceError>) -> Result<ProjectId, SurfaceErrorCode> {
        result.map(|grant| grant.project).map_err(|err| err.code)
    }

    fn missing() -> SurfaceError {
        refuse(SurfaceErrorCode::BadInput, "project")
    }

    #[test]
    fn wait_budget_is_capped_at_55() {
        assert_eq!(wait_budget(600), Duration::from_secs(55));
        assert_eq!(wait_budget(55), Duration::from_secs(55));
        assert_eq!(wait_budget(5), Duration::from_secs(5));
        assert_eq!(wait_budget(0), Duration::ZERO);
    }

    #[test]
    fn authorize_follows_the_class_table() {
        let own = Some(ProjectId(3));
        let other = Some(ProjectId(4));
        let cases = [
            (agent(false), Class::Read, own, Ok(ProjectId(3))),
            (agent(false), Class::Read, None, Ok(ProjectId(3))),
            (
                agent(false),
                Class::Write,
                None,
                Err(SurfaceErrorCode::NotAllowed),
            ),
            (agent(true), Class::Write, None, Ok(ProjectId(3))),
            (
                agent(true),
                Class::Write,
                other,
                Err(SurfaceErrorCode::NeedsGrant),
            ),
            (
                agent(true),
                Class::Read,
                other,
                Err(SurfaceErrorCode::NeedsGrant),
            ),
            (
                agent(true),
                Class::External,
                None,
                Err(SurfaceErrorCode::NeedsApproval),
            ),
            (
                agent(true),
                Class::Destructive,
                None,
                Err(SurfaceErrorCode::NeedsApproval),
            ),
            (
                agent(true),
                Class::Admin,
                None,
                Err(SurfaceErrorCode::NotAllowed),
            ),
            (Caller::User, Class::Admin, other, Ok(ProjectId(4))),
            (
                Caller::User,
                Class::Write,
                None,
                Err(SurfaceErrorCode::BadInput),
            ),
        ];
        for (caller, class, target, expected) in cases {
            let got = code(authorize(&caller, class, Scope::Project, target, missing));
            assert_eq!(got, expected, "{class:?} {target:?}");
        }
        let app = authorize(&Caller::User, Class::Read, Scope::App, None, missing);
        assert!(app.is_ok_and(|grant| grant.only_project.is_none()));
    }

    #[test]
    fn turn_topics_name_their_session() {
        assert_eq!(
            topic_session(&Topic::session(SessionId(42))),
            Some(SessionId(42))
        );
        assert_eq!(topic_session(&Topic::project(ProjectId(42))), None);
        assert_eq!(topic_session(&Topic::daemon()), None);
    }
}
