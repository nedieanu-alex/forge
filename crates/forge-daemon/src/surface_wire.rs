use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::Duration;

use forge_core::browser::TabOwner;
use forge_core::hydra::{HeadRecord, McpCap, McpScope};
use forge_core::ipc::{IpcError, IpcErrorCode, Reply, Request};
use forge_core::ipc_browser::{BrowserAdmin, BrowserRequest, BrowserResponse, BrowserServiceReply};
use forge_core::ipc_session::SessionCall;
use forge_core::ipc_term::{TermInfo, TermReply, TermRequest};
use forge_core::settings::WORKSPACE_GRANT;
use forge_core::surface::catalogue::{input_project, validate_act, validate_read};
use forge_core::surface::{
    ActOutcome, BindCtx, Class, EventSpec, Exposure, ReadOutcome, RenderCtx, Schema,
    SchemaViolation, Scope, SurfaceError, SurfaceErrorCode, Target, TargetSession, WaitOutcome,
    catalogue, exposure, request_target,
};
use forge_core::{Event, EventSeq, ProjectId, SessionId, Topic, now_ms};
use forge_store::StoreError;

use crate::hub::blocking;
use crate::hydra_wire::McpCaps;
use crate::server::{ConnectionState, Shared, handle_request};

pub(crate) const MAX_WAIT_S: u32 = 55;
const MAX_WAIT_LINES: usize = 20;
const MAX_CROSS_SESSION: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkspaceGrant {
    None,
    Read,
    Write,
}

impl WorkspaceGrant {
    fn of(value: Option<&serde_json::Value>) -> Self {
        match value.and_then(serde_json::Value::as_str) {
            Some("read") => WorkspaceGrant::Read,
            Some("write") => WorkspaceGrant::Write,
            Some(_) | None => WorkspaceGrant::None,
        }
    }

    fn allows(self, class: Class) -> bool {
        match self {
            WorkspaceGrant::None => false,
            WorkspaceGrant::Read => class == Class::Read,
            WorkspaceGrant::Write => matches!(class, Class::Read | Class::Write),
        }
    }
}

pub(crate) enum Caller {
    User,
    Agent {
        session: SessionId,
        project: ProjectId,
        scope: McpScope,
        grant: WorkspaceGrant,
    },
}

impl Caller {
    fn session(&self) -> Option<SessionId> {
        match self {
            Caller::User => None,
            Caller::Agent { session, .. } => Some(*session),
        }
    }
}

tokio::task_local! {
    pub(crate) static ACTOR: Option<SessionId>;
}

pub(crate) fn current_actor() -> Option<SessionId> {
    ACTOR.try_with(|actor| *actor).ok().flatten()
}

struct Grant {
    project: ProjectId,
    only_project: Option<ProjectId>,
    self_served: bool,
}

enum Facts {
    None,
    Session(Option<TargetSession>),
    Terminal(Option<TermInfo>),
    Tab(Option<TabOwner>),
    Head(Option<HeadRecord>),
}

struct Door {
    me: SessionId,
    own: ProjectId,
    workspace: WorkspaceGrant,
    class: Class,
    self_served: bool,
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
            "project {} is not this turn's project; reaching it needs workspace.grant (read or write) on your project, which only the user can set",
            project.0
        ),
    )
}

fn reach(
    own: ProjectId,
    grant: WorkspaceGrant,
    class: Class,
    project: ProjectId,
) -> Result<(), SurfaceError> {
    if project == own || grant.allows(class) {
        Ok(())
    } else {
        Err(needs_grant(project))
    }
}

fn only_reads() -> SurfaceError {
    refuse(
        SurfaceErrorCode::NotAllowed,
        "Plan and Ask turns only read; ask the user to switch to Build",
    )
}

fn not_found(message: String, next: Option<&str>) -> SurfaceError {
    SurfaceError {
        next: next.map(str::to_owned),
        ..refuse(SurfaceErrorCode::NotFound, message)
    }
}

fn no_session(session: SessionId) -> SurfaceError {
    not_found(
        format!("no session #{}", session.0),
        Some("forge_read(\"sessions\") lists this project's sessions"),
    )
}

fn own_session_refusal(req: &Request) -> Option<&'static str> {
    match req {
        Request::StartTurn(_) => {
            Some("this is your own session; end your turn instead of sending to yourself")
        }
        Request::InterruptTurn { .. } => {
            Some("this is your own turn; end your turn instead of interrupting it")
        }
        Request::Rewind { .. } => {
            Some("you cannot rewind your own session; use session.compact or ask the user")
        }
        Request::DeleteSession { .. } => Some("you cannot delete your own session; ask the user"),
        _ => None,
    }
}

fn writes_terminal(req: &Request) -> bool {
    match req {
        Request::Term { request } => match request {
            TermRequest::Input { .. } | TermRequest::Close { .. } | TermRequest::Resize { .. } => {
                true
            }
            TermRequest::Open { .. }
            | TermRequest::List { .. }
            | TermRequest::Subscribe { .. }
            | TermRequest::Snapshot { .. }
            | TermRequest::State { .. } => false,
        },
        _ => true,
    }
}

fn writes_tab(req: &Request) -> bool {
    match req {
        Request::Browser { request, .. } => match request {
            BrowserRequest::Still { .. } | BrowserRequest::Subscribe { .. } => false,
            BrowserRequest::View { .. }
            | BrowserRequest::Admin(
                BrowserAdmin::CloseTab { .. } | BrowserAdmin::SetEnabled { .. },
            )
            | BrowserRequest::AgentCall { .. }
            | BrowserRequest::Control { .. }
            | BrowserRequest::Input { .. }
            | BrowserRequest::Navigate { .. }
            | BrowserRequest::History { .. }
            | BrowserRequest::SetDevice { .. }
            | BrowserRequest::OpenUserTab { .. }
            | BrowserRequest::Steer { .. }
            | BrowserRequest::Unsubscribe { .. }
            | BrowserRequest::HostViews
            | BrowserRequest::ViewFailed { .. } => true,
        },
        _ => true,
    }
}

fn crosses_session(me: SessionId, req: &Request) -> bool {
    match req {
        Request::StartTurn(start) => start.session != me,
        Request::Session {
            call: SessionCall::Handoff(_) | SessionCall::Fork { .. },
        } => true,
        _ => false,
    }
}

fn count_cross_session(
    caps: &McpCaps,
    cap: &McpCap,
    me: SessionId,
    req: &Request,
) -> Result<(), SurfaceError> {
    if crosses_session(me, req) && caps.bump_cross_session(cap) > MAX_CROSS_SESSION {
        return Err(refuse(
            SurfaceErrorCode::NotAllowed,
            format!(
                "{MAX_CROSS_SESSION} cross-session calls per turn; this turn has used them all"
            ),
        ));
    }
    Ok(())
}

impl Door {
    fn decide(
        &self,
        req: &Request,
        target: Target,
        prefetched: Option<&TargetSession>,
        facts: &Facts,
    ) -> Result<(), SurfaceError> {
        if self.self_served && target != Target::Session(self.me) {
            return Err(only_reads());
        }
        match (target, facts) {
            (Target::None, _) => self.untargeted(req, prefetched),
            (Target::Project(project), _) => reach(self.own, self.workspace, self.class, project),
            (Target::NewProject, _) => {
                if self.workspace == WorkspaceGrant::Write {
                    Ok(())
                } else {
                    Err(refuse(
                        SurfaceErrorCode::NeedsGrant,
                        "opening a project needs the workspace write grant; ask the user",
                    ))
                }
            }
            (Target::Session(_), Facts::Session(Some(found))) => self.session(req, found),
            (Target::Session(session), _) => Err(no_session(session)),
            (Target::Terminal(terminal), Facts::Terminal(Some(info))) => {
                reach(self.own, self.workspace, self.class, info.project)?;
                if writes_terminal(req) && info.opened_by != Some(self.me) {
                    let whose = info.opened_by.map_or_else(
                        || "the user's".to_owned(),
                        |session| format!("session #{}'s", session.0),
                    );
                    return Err(refuse(
                        SurfaceErrorCode::NotAllowed,
                        format!(
                            "terminal #{} is {whose}; you may read it, not type into it or close it",
                            terminal.0
                        ),
                    ));
                }
                Ok(())
            }
            (Target::Terminal(terminal), _) => Err(not_found(
                format!("no terminal #{} in this project", terminal.0),
                None,
            )),
            (Target::Tab(tab), Facts::Tab(Some(owner))) => {
                if writes_tab(req) && *owner != (TabOwner::Agent { session: self.me }) {
                    let whose = match owner {
                        TabOwner::User => "the user's".to_owned(),
                        TabOwner::Agent { session } => format!("session #{}'s", session.0),
                    };
                    return Err(refuse(
                        SurfaceErrorCode::NotAllowed,
                        format!(
                            "tab #{} is {whose}; you may only close your own tabs",
                            tab.0
                        ),
                    ));
                }
                Ok(())
            }
            (Target::Tab(tab), _) => Err(not_found(
                format!("no tab #{} in this project", tab.0),
                None,
            )),
            (Target::Head { lead, .. }, Facts::Head(Some(record)))
                if record.lead == self.me && lead.is_none_or(|lead| lead == self.me) =>
            {
                Ok(())
            }
            (Target::Head { head, .. }, _) => Err(not_found(
                format!("head #{} is not one of your heads", head.0),
                None,
            )),
        }
    }

    fn session(&self, req: &Request, found: &TargetSession) -> Result<(), SurfaceError> {
        reach(
            self.own,
            self.workspace,
            self.class,
            found.row.session.project,
        )?;
        if found.row.session.id == self.me
            && let Some(instead) = own_session_refusal(req)
        {
            return Err(refuse(SurfaceErrorCode::NotAllowed, instead));
        }
        Ok(())
    }

    fn untargeted(
        &self,
        req: &Request,
        prefetched: Option<&TargetSession>,
    ) -> Result<(), SurfaceError> {
        let Request::InterruptTurn { turn } = req else {
            return Ok(());
        };
        let Some(found) = prefetched else {
            return Err(not_found(
                format!("turn #{} is not running in a session you named", turn.0),
                Some("name the session: {\"session\": 42}"),
            ));
        };
        self.session(req, found)?;
        if found.running_turn == Some(*turn) {
            Ok(())
        } else {
            Err(not_found(
                format!(
                    "turn #{} is not running in session #{}",
                    turn.0, found.row.session.id.0
                ),
                None,
            ))
        }
    }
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
    let project = row.session.project;
    let grant = crate::settings_wire::value(shared, project, WORKSPACE_GRANT)
        .await
        .map_err(|err| internal(&err))?;
    Ok(Caller::Agent {
        session,
        project,
        scope,
        grant: WorkspaceGrant::of(grant.as_ref()),
    })
}

async fn target_session(
    shared: &Shared,
    session: SessionId,
) -> Result<Option<TargetSession>, SurfaceError> {
    blocking(&shared.store, move |s| {
        let row = match s.session_row(session) {
            Ok(row) => row,
            Err(StoreError::NotFound(_)) => return Ok(None),
            Err(err) => return Err(err),
        };
        let running_turn = s
            .open_turns()?
            .into_iter()
            .find(|turn| turn.session == session)
            .map(|turn| turn.id);
        let is_head = s.head_by_session(session)?.is_some();
        Ok(Some(TargetSession {
            row,
            running_turn,
            is_head,
        }))
    })
    .await
    .map_err(|err| internal(&err))
}

async fn prefetch_session(
    shared: &Shared,
    caller: &Caller,
    input: &serde_json::Value,
    scope: Scope,
    class: Class,
) -> Result<Option<TargetSession>, SurfaceError> {
    let named = input
        .get("session")
        .and_then(serde_json::Value::as_i64)
        .map(SessionId);
    let session = match (named, caller) {
        (Some(session), _) => session,
        (None, Caller::Agent { session, .. }) if scope == Scope::Session => *session,
        (None, Caller::Agent { .. } | Caller::User) => return Ok(None),
    };
    let found = target_session(shared, session)
        .await?
        .ok_or_else(|| no_session(session))?;
    if let Caller::Agent { project, grant, .. } = *caller {
        reach(project, grant, class, found.row.session.project)?;
    }
    Ok(Some(found))
}

async fn project_root(shared: &Shared, project: ProjectId) -> Result<PathBuf, SurfaceError> {
    if project == ProjectId(0) {
        return Ok(PathBuf::new());
    }
    let projects = blocking(&shared.store, |s| s.projects())
        .await
        .map_err(|err| internal(&err))?;
    Ok(projects
        .into_iter()
        .find(|p| p.id == project)
        .map(|p| p.root)
        .unwrap_or_default())
}

async fn bind_ctx(
    shared: &Shared,
    caller: &Caller,
    grant: &Grant,
    session: Option<TargetSession>,
) -> Result<BindCtx, SurfaceError> {
    Ok(BindCtx {
        project: grant.project,
        root: project_root(shared, grant.project).await?,
        caller: caller.session(),
        session,
    })
}

async fn target_facts(
    shared: &Shared,
    connection: &ConnectionState,
    own: ProjectId,
    ctx: &BindCtx,
    target: Target,
) -> Result<Facts, SurfaceError> {
    match target {
        Target::None | Target::Project(_) | Target::NewProject => Ok(Facts::None),
        Target::Session(session) => match &ctx.session {
            Some(known) if known.row.session.id == session => {
                Ok(Facts::Session(Some(known.clone())))
            }
            Some(_) | None => target_session(shared, session).await.map(Facts::Session),
        },
        Target::Terminal(terminal) => {
            let state = Request::Term {
                request: TermRequest::State { terminal },
            };
            match handle_request(shared, connection, state).await {
                Ok((
                    Reply::Term {
                        reply: TermReply::State { terminal },
                    },
                    None,
                )) => Ok(Facts::Terminal(Some(terminal))),
                Ok(_) => Ok(Facts::Terminal(None)),
                Err(err) if err.code == IpcErrorCode::BadRequest => Ok(Facts::Terminal(None)),
                Err(err) => Err(from_ipc(err)),
            }
        }
        Target::Tab(tab) => {
            let view = Request::Browser {
                cap: None,
                request: BrowserRequest::View { project: own },
            };
            match handle_request(shared, connection, view).await {
                Ok((
                    Reply::Browser {
                        reply:
                            BrowserResponse {
                                result: Ok(BrowserServiceReply::View { view }),
                            },
                    },
                    None,
                )) => Ok(Facts::Tab(
                    view.tabs
                        .iter()
                        .find(|row| row.id == tab)
                        .map(|row| row.owner),
                )),
                Ok(_) => Ok(Facts::Tab(None)),
                Err(err) => Err(from_ipc(err)),
            }
        }
        Target::Head { head, .. } => blocking(&shared.store, move |s| match s.head(head) {
            Ok(record) => Ok(Some(record)),
            Err(StoreError::NotFound(_)) => Ok(None),
            Err(err) => Err(err),
        })
        .await
        .map(Facts::Head)
        .map_err(|err| internal(&err)),
    }
}

async fn check_target(
    shared: &Shared,
    connection: &ConnectionState,
    caller: &Caller,
    class: Class,
    grant: &Grant,
    ctx: &BindCtx,
    req: &Request,
) -> Result<(), SurfaceError> {
    let Caller::Agent {
        session,
        project,
        grant: workspace,
        ..
    } = *caller
    else {
        return Ok(());
    };
    let door = Door {
        me: session,
        own: project,
        workspace,
        class,
        self_served: grant.self_served,
    };
    let target = request_target(req);
    let facts = target_facts(shared, connection, project, ctx, target).await?;
    door.decide(req, target, ctx.session.as_ref(), &facts)
}

fn authorize(
    caller: &Caller,
    class: Class,
    scope: Scope,
    target: Option<ProjectId>,
    self_service: bool,
    missing: impl FnOnce() -> SurfaceError,
) -> Result<Grant, SurfaceError> {
    match *caller {
        Caller::User => match (scope, target) {
            (_, Some(project)) => Ok(Grant {
                project,
                only_project: None,
                self_served: false,
            }),
            (Scope::App, None) => Ok(Grant {
                project: ProjectId(0),
                only_project: None,
                self_served: false,
            }),
            (Scope::Project | Scope::Site | Scope::Session, None) => Err(missing()),
        },
        Caller::Agent {
            project: own,
            scope: turn,
            grant: workspace,
            ..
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
            if let Some(other) = target {
                reach(own, workspace, class, other)?;
            }
            let self_served = class == Class::Write && !turn.allows_build();
            if self_served && !self_service {
                return Err(only_reads());
            }
            Ok(Grant {
                project: target.unwrap_or(own),
                only_project: Some(own),
                self_served,
            })
        }
    }
}

async fn run_typed(
    shared: &Shared,
    connection: &ConnectionState,
    actor: Option<SessionId>,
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
    match ACTOR
        .scope(actor, handle_request(shared, connection, typed))
        .await
    {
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
    let session = prefetch_session(shared, &caller, input, spec.scope, spec.class).await?;
    let own = session
        .as_ref()
        .is_some_and(|found| Some(found.row.session.id) == caller.session());
    let target = input_project(input).or(session.as_ref().map(|found| found.row.session.project));
    let grant = authorize(
        &caller,
        spec.class,
        spec.scope,
        target,
        spec.self_service && own,
        || {
            missing_project(
                spec.id,
                &spec.input,
                format!("forge_do(\"{}\", {{\"project\": 1}})", spec.id),
            )
        },
    )
    .map_err(|err| match (err.code, spec.person) {
        (SurfaceErrorCode::NeedsApproval, Some(person)) => SurfaceError {
            next: Some(person.to_owned()),
            ..err
        },
        _ => err,
    })?;
    let ctx = bind_ctx(shared, &caller, &grant, session).await?;
    let typed = (spec.bind)(input, &ctx)?;
    check_target(
        shared, connection, &caller, spec.class, &grant, &ctx, &typed,
    )
    .await?;
    if let (Some(cap), Some(me)) = (cap, caller.session()) {
        count_cross_session(&shared.caps, cap, me, &typed)?;
    }
    let reply = run_typed(
        shared,
        connection,
        caller.session(),
        typed,
        Exposure::Action(spec.id),
        spec.id,
    )
    .await?;
    let ctx = RenderCtx {
        now_ms: now_ms(),
        rev: rev(shared).await,
        only_project: grant.only_project,
        caller: caller.session(),
    };
    (spec.render)(reply, input, &ctx)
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
    let session = prefetch_session(shared, &caller, params, spec.scope, Class::Read).await?;
    let target = input_project(params).or(session.as_ref().map(|found| found.row.session.project));
    let grant = authorize(&caller, Class::Read, spec.scope, target, false, || {
        missing_project(
            spec.id,
            &spec.params,
            format!("forge_read(\"{}\", {{\"project\": 1}})", spec.id),
        )
    })?;
    let ctx = bind_ctx(shared, &caller, &grant, session).await?;
    let typed = (spec.bind)(params, &ctx)?;
    check_target(
        shared,
        connection,
        &caller,
        Class::Read,
        &grant,
        &ctx,
        &typed,
    )
    .await?;
    let reply = run_typed(
        shared,
        connection,
        caller.session(),
        typed,
        Exposure::Resource(spec.id),
        spec.id,
    )
    .await?;
    let ctx = RenderCtx {
        now_ms: now_ms(),
        rev: rev(shared).await,
        only_project: grant.only_project,
        caller: caller.session(),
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

fn topic_project(topic: &Topic) -> Option<ProjectId> {
    topic
        .as_str()
        .strip_prefix("project:")?
        .parse()
        .ok()
        .map(ProjectId)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TopicOwner {
    Project(ProjectId),
    Session(SessionId),
    Nobody,
}

fn topic_owner(topic: &Topic) -> TopicOwner {
    match (topic_project(topic), topic_session(topic)) {
        (Some(project), _) => TopicOwner::Project(project),
        (None, Some(session)) => TopicOwner::Session(session),
        (None, None) => TopicOwner::Nobody,
    }
}

fn deliver(
    spec: &EventSpec,
    event: &Event,
    own: Option<ProjectId>,
    project: Option<ProjectId>,
) -> Option<String> {
    if own.is_some_and(|own| project != Some(own)) {
        return None;
    }
    (spec.render)(event)
}

async fn event_line(
    shared: &Shared,
    specs: &[&'static EventSpec],
    event: &Event,
    own: Option<ProjectId>,
    projects: &mut HashMap<SessionId, Option<ProjectId>>,
) -> Option<String> {
    let spec = specs.iter().find(|spec| spec.hub_kind == event.kind)?;
    let project = match (own, topic_owner(&event.topic)) {
        (None, _) | (Some(_), TopicOwner::Nobody) => None,
        (Some(_), TopicOwner::Project(project)) => Some(project),
        (Some(_), TopicOwner::Session(session)) => match projects.get(&session) {
            Some(project) => *project,
            None => {
                let project = session_project(shared, session).await;
                projects.insert(session, project);
                project
            }
        },
    };
    deliver(spec, event, own, project)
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
            session: SessionId(7),
            project: ProjectId(3),
            scope: McpScope::heads_and_index().with_build(build),
            grant: WorkspaceGrant::None,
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
            let got = code(authorize(
                &caller,
                class,
                Scope::Project,
                target,
                false,
                missing,
            ));
            assert_eq!(got, expected, "{class:?} {target:?}");
        }
        let app = authorize(&Caller::User, Class::Read, Scope::App, None, false, missing);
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
        assert_eq!(
            topic_project(&Topic::project(ProjectId(42))),
            Some(ProjectId(42))
        );
        assert_eq!(topic_project(&Topic::session(SessionId(42))), None);
    }

    const ME: SessionId = SessionId(7);
    const OTHER: SessionId = SessionId(8);
    const OWN: ProjectId = ProjectId(3);
    const ELSEWHERE: ProjectId = ProjectId(4);

    fn door(class: Class) -> Door {
        Door {
            me: ME,
            own: OWN,
            workspace: WorkspaceGrant::None,
            class,
            self_served: false,
        }
    }

    fn found(session: SessionId, project: ProjectId, running: Option<i64>) -> TargetSession {
        TargetSession {
            row: forge_core::agent::SessionRow {
                session: forge_core::Session {
                    id: session,
                    project,
                    title: "work".into(),
                    created_at_ms: 1,
                },
                status: forge_core::agent::SessionStatus::Idle,
                last_active_ms: 1,
                checkpoint: None,
                settings: forge_core::agent::SessionSettings::default(),
            },
            running_turn: running.map(forge_core::agent::TurnId),
            is_head: false,
        }
    }

    fn decide(door: &Door, req: &Request, facts: &Facts) -> Result<(), SurfaceErrorCode> {
        door.decide(req, request_target(req), None, facts)
            .map_err(|err| err.code)
    }

    fn send(session: SessionId) -> Request {
        Request::StartTurn(forge_core::agent::StartTurn {
            session,
            prompt: "hi".into(),
            mode: forge_core::agent::AgentMode::Build,
            engine: forge_core::engine::EngineKind::Claude,
            model: None,
            effort: None,
            attachments: Vec::new(),
            approves_plan: None,
            acp: None,
        })
    }

    fn patch(session: SessionId) -> Request {
        Request::Session {
            call: SessionCall::PatchLedger {
                session,
                rev: None,
                patch: forge_core::ledger::LedgerPatch::default(),
            },
        }
    }

    fn transcript(session: SessionId) -> Request {
        Request::Session {
            call: SessionCall::Transcript {
                session,
                before: None,
                turns: 3,
                full_turn: None,
            },
        }
    }

    fn term(request: TermRequest) -> Request {
        Request::Term { request }
    }

    fn terminal(opened_by: Option<SessionId>, project: ProjectId) -> Facts {
        Facts::Terminal(Some(TermInfo {
            id: forge_core::ipc_term::TermId(3),
            project,
            kind: forge_core::ipc_term::TermKind::Shell,
            cwd: PathBuf::from("p"),
            shell: PathBuf::from("sh"),
            size: forge_core::ipc_term::TermSize { cols: 80, rows: 24 },
            running: true,
            exit: None,
            opened_by,
        }))
    }

    fn close_tab() -> Request {
        Request::Browser {
            cap: None,
            request: BrowserRequest::Admin(BrowserAdmin::CloseTab {
                tab: forge_core::browser::TabId(5),
            }),
        }
    }

    #[test]
    fn agent_cannot_name_a_session_in_another_project() {
        let foreign = Facts::Session(Some(found(OTHER, ELSEWHERE, None)));
        assert_eq!(
            decide(&door(Class::Read), &transcript(OTHER), &foreign),
            Err(SurfaceErrorCode::NeedsGrant)
        );
        assert_eq!(
            decide(&door(Class::Write), &send(OTHER), &foreign),
            Err(SurfaceErrorCode::NeedsGrant)
        );
        assert_eq!(
            decide(
                &door(Class::Read),
                &transcript(OTHER),
                &Facts::Session(None)
            ),
            Err(SurfaceErrorCode::NotFound)
        );
        let sibling = Facts::Session(Some(found(OTHER, OWN, None)));
        assert_eq!(decide(&door(Class::Write), &send(OTHER), &sibling), Ok(()));
        assert_eq!(
            reach(OWN, WorkspaceGrant::None, Class::Read, ELSEWHERE).map_err(|err| err.code),
            Err(SurfaceErrorCode::NeedsGrant)
        );
        assert!(reach(OWN, WorkspaceGrant::Read, Class::Read, ELSEWHERE).is_ok());
        assert!(reach(OWN, WorkspaceGrant::Read, Class::Write, ELSEWHERE).is_err());
        assert!(reach(OWN, WorkspaceGrant::Write, Class::Write, ELSEWHERE).is_ok());
    }

    #[test]
    fn own_session_cannot_be_sent_to_interrupted_rewound_or_deleted() {
        let mine = found(ME, OWN, Some(11));
        let facts = Facts::Session(Some(mine.clone()));
        let refused = [
            send(ME),
            Request::Rewind {
                session: ME,
                checkpoint: 1,
            },
            Request::DeleteSession { session: ME },
        ];
        for req in &refused {
            assert_eq!(
                decide(&door(Class::Destructive), req, &facts),
                Err(SurfaceErrorCode::NotAllowed),
                "{req:?}"
            );
        }
        let interrupt = Request::InterruptTurn {
            turn: forge_core::agent::TurnId(11),
        };
        let own = door(Class::Write).decide(&interrupt, Target::None, Some(&mine), &Facts::None);
        assert_eq!(
            own.map_err(|err| err.code),
            Err(SurfaceErrorCode::NotAllowed)
        );
        let sibling = found(OTHER, OWN, Some(11));
        let other =
            door(Class::Write).decide(&interrupt, Target::None, Some(&sibling), &Facts::None);
        assert!(other.is_ok(), "{other:?}");
        let idle = found(OTHER, OWN, None);
        let stale = door(Class::Write).decide(&interrupt, Target::None, Some(&idle), &Facts::None);
        assert_eq!(
            stale.map_err(|err| err.code),
            Err(SurfaceErrorCode::NotFound)
        );
        let unnamed = door(Class::Write).decide(&interrupt, Target::None, None, &Facts::None);
        assert_eq!(
            unnamed.map_err(|err| err.code),
            Err(SurfaceErrorCode::NotFound)
        );
    }

    #[test]
    fn self_service_patch_passes_in_plan_mode() {
        let plan = agent(false);
        let grant = authorize(
            &plan,
            Class::Write,
            Scope::Session,
            Some(OWN),
            true,
            missing,
        );
        let grant = grant.expect("self-service passes in Plan");
        assert!(grant.self_served);
        let refused = authorize(
            &plan,
            Class::Write,
            Scope::Session,
            Some(OWN),
            false,
            missing,
        );
        assert_eq!(code(refused), Err(SurfaceErrorCode::NotAllowed));

        let served = Door {
            self_served: grant.self_served,
            ..door(Class::Write)
        };
        let mine = Facts::Session(Some(found(ME, OWN, None)));
        assert_eq!(decide(&served, &patch(ME), &mine), Ok(()));
        let sibling = Facts::Session(Some(found(OTHER, OWN, None)));
        assert_eq!(
            decide(&served, &patch(OTHER), &sibling),
            Err(SurfaceErrorCode::NotAllowed)
        );
        assert_eq!(
            decide(&served, &send(OTHER), &sibling),
            Err(SurfaceErrorCode::NotAllowed)
        );
        let build = authorize(
            &agent(true),
            Class::Write,
            Scope::Session,
            Some(OWN),
            false,
            missing,
        );
        assert!(build.is_ok_and(|grant| !grant.self_served));
    }

    #[test]
    fn write_to_a_users_terminal_is_refused() {
        let input = term(TermRequest::Input {
            terminal: forge_core::ipc_term::TermId(3),
            data: forge_core::ipc_term::TermBytes::new(b"ls\r".to_vec()),
        });
        let close = term(TermRequest::Close {
            terminal: forge_core::ipc_term::TermId(3),
        });
        let snapshot = term(TermRequest::Snapshot {
            terminal: forge_core::ipc_term::TermId(3),
        });
        let users = terminal(None, OWN);
        let err = door(Class::Write)
            .decide(&input, request_target(&input), None, &users)
            .expect_err("the user's terminal");
        assert_eq!(err.code, SurfaceErrorCode::NotAllowed);
        assert_eq!(
            err.message,
            "terminal #3 is the user's; you may read it, not type into it or close it"
        );
        assert_eq!(
            decide(&door(Class::Write), &close, &users),
            Err(SurfaceErrorCode::NotAllowed)
        );
        assert_eq!(
            decide(&door(Class::Write), &input, &terminal(Some(OTHER), OWN)),
            Err(SurfaceErrorCode::NotAllowed)
        );
        assert_eq!(decide(&door(Class::Read), &snapshot, &users), Ok(()));
        assert_eq!(
            decide(&door(Class::Write), &input, &terminal(Some(ME), OWN)),
            Ok(())
        );
        assert_eq!(
            decide(&door(Class::Read), &snapshot, &terminal(None, ELSEWHERE)),
            Err(SurfaceErrorCode::NeedsGrant)
        );
        assert_eq!(
            decide(&door(Class::Write), &input, &Facts::Terminal(None)),
            Err(SurfaceErrorCode::NotFound)
        );
    }

    #[test]
    fn closing_another_sessions_tab_is_refused() {
        let owned = |owner| Facts::Tab(Some(owner));
        assert_eq!(
            decide(
                &door(Class::Write),
                &close_tab(),
                &owned(TabOwner::Agent { session: OTHER })
            ),
            Err(SurfaceErrorCode::NotAllowed)
        );
        assert_eq!(
            decide(&door(Class::Write), &close_tab(), &owned(TabOwner::User)),
            Err(SurfaceErrorCode::NotAllowed)
        );
        assert_eq!(
            decide(&door(Class::Write), &close_tab(), &Facts::Tab(None)),
            Err(SurfaceErrorCode::NotFound)
        );
        assert_eq!(
            decide(
                &door(Class::Write),
                &close_tab(),
                &owned(TabOwner::Agent { session: ME })
            ),
            Ok(())
        );
    }

    #[test]
    fn head_of_another_lead_is_not_found() {
        let diff = |lead| Request::Heads {
            cap: None,
            lead,
            call: forge_core::hydra::HeadCall::Diff {
                head: forge_core::hydra::HeadId(2),
            },
        };
        let record = |lead| {
            Facts::Head(Some(HeadRecord {
                id: forge_core::hydra::HeadId(2),
                lead,
                session: SessionId(30),
                slug: forge_core::hydra::HeadSlug::try_from("fix-bug").expect("slug"),
                role: forge_core::hydra::RoleId::try_from("coder").expect("role"),
                spec: forge_core::hydra::EngineSpec {
                    engine: forge_core::engine::EngineKind::Claude,
                    model: None,
                    effort: None,
                    agent: None,
                },
                branch: None,
                base_oid: None,
                merged_tip: None,
                pending_message: None,
                created_ms: 1,
                closed_ms: None,
            }))
        };
        let read = door(Class::Read);
        assert_eq!(decide(&read, &diff(None), &record(ME)), Ok(()));
        assert_eq!(decide(&read, &diff(Some(ME)), &record(ME)), Ok(()));
        assert_eq!(
            decide(&read, &diff(None), &record(OTHER)),
            Err(SurfaceErrorCode::NotFound)
        );
        assert_eq!(
            decide(&read, &diff(Some(OTHER)), &record(ME)),
            Err(SurfaceErrorCode::NotFound)
        );
        assert_eq!(
            decide(&read, &diff(None), &Facts::Head(None)),
            Err(SurfaceErrorCode::NotFound)
        );
    }

    #[test]
    fn new_project_needs_the_write_grant() {
        let open = Request::OpenProject {
            root: PathBuf::from("p"),
        };
        assert_eq!(
            decide(&door(Class::Write), &open, &Facts::None),
            Err(SurfaceErrorCode::NeedsGrant)
        );
        let granted = Door {
            workspace: WorkspaceGrant::Write,
            ..door(Class::Write)
        };
        assert_eq!(decide(&granted, &open, &Facts::None), Ok(()));
    }

    #[tokio::test]
    async fn actor_is_none_for_people_and_typed_requests() {
        assert_eq!(current_actor(), None);
        let people = ACTOR
            .scope(Caller::User.session(), async { current_actor() })
            .await;
        assert_eq!(people, None);
        let agent_caller = agent(true);
        let agent = ACTOR
            .scope(agent_caller.session(), async {
                tokio::task::yield_now().await;
                current_actor()
            })
            .await;
        assert_eq!(agent, Some(ME));
        let spawned = ACTOR
            .scope(Some(ME), async {
                tokio::spawn(async { current_actor() }).await.ok().flatten()
            })
            .await;
        assert_eq!(spawned, None);
        assert_eq!(current_actor(), None);
    }

    fn render_exited(event: &Event) -> Option<String> {
        Some(format!("{} {}", event.topic.as_str(), event.kind))
    }

    static EXITED: EventSpec = EventSpec {
        topic: "terminal.exited",
        feature: "terminal",
        help: "a terminal exited",
        hub_kind: "term.exited",
        render: render_exited,
    };

    #[test]
    fn wait_delivers_own_project_topic_events_only() {
        let line = |topic: Topic, own: Option<ProjectId>| {
            let project = match topic_owner(&topic) {
                TopicOwner::Project(project) => Some(project),
                TopicOwner::Session(_) | TopicOwner::Nobody => None,
            };
            let event = Event {
                seq: EventSeq(1),
                at_ms: 1,
                topic,
                kind: "term.exited".into(),
                payload: serde_json::json!({}),
            };
            deliver(&EXITED, &event, own, project)
        };
        assert_eq!(
            line(Topic::project(OWN), Some(OWN)).as_deref(),
            Some("project:3 term.exited")
        );
        assert_eq!(line(Topic::project(ELSEWHERE), Some(OWN)), None);
        assert_eq!(line(Topic::daemon(), Some(OWN)), None);
        assert_eq!(line(Topic::new("project:three"), Some(OWN)), None);
        assert_eq!(line(Topic::heads(ME), Some(OWN)), None);
        assert!(line(Topic::project(ELSEWHERE), None).is_some());
        assert!(line(Topic::daemon(), None).is_some());
        assert_eq!(topic_owner(&Topic::session(ME)), TopicOwner::Session(ME));
    }

    #[test]
    fn ninth_cross_session_call_is_refused() {
        let caps = McpCaps::default();
        let cap = caps.mint(ME, McpScope::heads_and_index().with_build(true));
        let fork = Request::Session {
            call: SessionCall::Fork {
                session: ME,
                title: None,
                brief: None,
            },
        };
        assert!(count_cross_session(&caps, &cap, ME, &transcript(OTHER)).is_ok());
        assert!(count_cross_session(&caps, &cap, ME, &send(ME)).is_ok());
        for _ in 0..7 {
            assert!(count_cross_session(&caps, &cap, ME, &send(OTHER)).is_ok());
        }
        assert!(count_cross_session(&caps, &cap, ME, &fork).is_ok());
        let ninth = count_cross_session(&caps, &cap, ME, &send(OTHER)).expect_err("ninth");
        assert_eq!(ninth.code, SurfaceErrorCode::NotAllowed);
        assert_eq!(
            ninth.message,
            "8 cross-session calls per turn; this turn has used them all"
        );
        let other = caps.mint(ME, McpScope::heads_and_index().with_build(true));
        assert!(count_cross_session(&caps, &other, ME, &send(OTHER)).is_ok());
        caps.revoke_cap(&cap);
        assert!(count_cross_session(&caps, &cap, ME, &send(OTHER)).is_err());
    }
}
