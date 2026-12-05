//! Wire types for the UI <-> daemon connection. Frames are NDJSON, one message per line.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::acp::{AcpAgentInfo, AgentId, UserAgent};
use crate::agent::{
    EffortLevel, ModelChoice, ModelId, SessionPatch, SessionRow, StartTurn, TurnId,
};
use crate::browser::{BrowserPush, TabId};
use crate::engine::{Capabilities, EngineKind};
use crate::hydra::{HeadCall, HeadReply, McpCap};
use crate::index::IndexCall;
use crate::ipc_browser::{BrowserRequest, BrowserResponse};
use crate::ipc_editor::{EditorCall, EditorReply};
use crate::ipc_index::IndexResponse;
use crate::ipc_repo::{RepoReply, RepoRequest};
use crate::ipc_session::{SessionCall, SessionReply};
use crate::ipc_settings::{SettingsCall, SettingsReply};
use crate::ipc_term::{TermBytes, TermId, TermReply, TermRequest};
use crate::surface::{ActOutcome, ReadOutcome, SurfaceError, WaitOutcome};
use crate::ui_drive::{UiCall, UiError, UiReply, UiRequest};
use crate::{Event, EventSeq, NewEvent, Project, ProjectId, SessionId, Topic, UnixMs};

/// Version of this protocol; the daemon rejects a different one.
pub const PROTOCOL_VERSION: u32 = 19;
/// Longest allowed frame (one line), in bytes.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;
/// How long a new connection has to send `Hello`.
pub const HELLO_TIMEOUT_MS: u64 = 2_000;

/// Client-chosen id that pairs a response with its request.
pub type RequestId = u64;
/// Daemon-chosen id of one subscription.
pub type SubId = u64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineInfo {
    pub kind: EngineKind,
    /// Command name, for example `claude`.
    pub command: String,
    /// Whether the CLI was detected or the backend is configured.
    pub installed: bool,
    pub version: Option<String>,
    pub capabilities: Capabilities,
    pub model_choices: Vec<ModelChoice>,
    /// The engine's current models with names and efforts, newest first (D134). Empty when
    /// no source knows them; the picker then falls back to `model_choices`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<ModelInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_source: Option<ModelSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp: Option<AcpAgentInfo>,
}

impl EngineInfo {
    pub fn is(&self, kind: EngineKind, agent: Option<&AgentId>) -> bool {
        self.kind == kind && self.acp.as_ref().map(|acp| &acp.agent) == agent
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// The id the CLI takes, for example `claude-opus-5-5`.
    pub id: ModelId,
    /// Full display name, for example "Claude Opus 5.5".
    pub name: String,
    /// Effort levels this model accepts, lowest first. Empty: the model has no effort.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<EffortLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<EffortLevel>,
    /// Release date `YYYY-MM-DD`, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released: Option<String>,
}

/// Where an engine's model list came from (D134).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelSource {
    /// The engine's own list (Codex cache, `opencode models`).
    Engine,
    /// The models.dev catalogue, fetched at the given time.
    Catalogue { fetched_at_ms: UnixMs },
    /// Forge's built-in list.
    BuiltIn,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ClientMsg {
    /// First frame of every connection.
    Hello {
        /// The secret from `<data>/ipc/token`.
        token: String,
        protocol: u32,
        /// Who is connecting, for logs.
        client: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        build: Option<String>,
    },
    /// A request; answered by one `ServerMsg::Response`.
    Request { id: RequestId, req: Request },
}

// Hand-written so the Hello token never reaches a log through `{:?}`.
impl std::fmt::Debug for ClientMsg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientMsg::Hello {
                protocol,
                client,
                build,
                ..
            } => f
                .debug_struct("Hello")
                .field("token", &"<redacted>")
                .field("protocol", protocol)
                .field("client", client)
                .field("build", build)
                .finish(),
            ClientMsg::Request { id, req } => f
                .debug_struct("Request")
                .field("id", id)
                .field("req", req)
                .finish(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Ping,
    Status,
    /// Append an event and broadcast it.
    Publish {
        event: NewEvent,
    },
    /// Replay events after `after`, then stream live ones.
    Subscribe {
        /// Last seq the client has seen; `None` replays everything.
        after: Option<EventSeq>,
        /// Only this topic; `None` means all.
        topic: Option<Topic>,
    },
    Unsubscribe {
        sub: SubId,
    },
    /// Open or create a project by root folder.
    OpenProject {
        /// Absolute project folder.
        root: PathBuf,
    },
    /// Known projects whose folder still exists, most recently used first.
    ListProjects,
    ListSessions {
        project: ProjectId,
    },
    CreateSession {
        project: ProjectId,
    },
    UpdateSession {
        session: SessionId,
        patch: SessionPatch,
    },
    /// Delete a session, its turns and its event references.
    DeleteSession {
        session: SessionId,
    },
    /// List engine CLI detections, capabilities and model choices.
    Engines,
    /// Turn the "Update model lists" switch on or off (D134). Turning it on fetches the
    /// catalogue now when it is due; the reply is the refreshed `Engines`.
    SetModelUpdates {
        on: bool,
    },
    ReadAgentOptions {
        agent: AgentId,
        project: Option<ProjectId>,
    },
    AddAgent {
        agent: UserAgent,
    },
    RemoveAgent {
        agent: AgentId,
    },
    StartTurn(StartTurn),
    /// Interrupt a running turn. Interrupt is idempotent.
    InterruptTurn {
        turn: TurnId,
    },
    Rewind {
        session: SessionId,
        checkpoint: u32,
    },
    Repo(RepoRequest),
    /// One code-index operation. MCP explore calls carry their turn capability;
    /// user-actor CLI and UI calls pass none.
    Index {
        cap: Option<McpCap>,
        call: IndexCall,
    },
    Shutdown,
    /// One Hydra head-service call. `cap` identifies a lead turn through the MCP
    /// server; without a cap the UI acts as the user and `lead` is required.
    Heads {
        /// Turn-scoped lead capability. Mutually exclusive with `lead`.
        cap: Option<McpCap>,
        lead: Option<SessionId>,
        call: HeadCall,
    },
    Term {
        request: TermRequest,
    },
    /// One browser request. `cap` identifies an agent turn through the MCP server;
    /// without a cap the UI acts as the user.
    Browser {
        cap: Option<McpCap>,
        request: BrowserRequest,
    },
    Act {
        cap: Option<McpCap>,
        action: String,
        input: serde_json::Value,
    },
    Read {
        cap: Option<McpCap>,
        resource: String,
        params: serde_json::Value,
    },
    Wait {
        cap: Option<McpCap>,
        topics: Vec<String>,
        session: Option<SessionId>,
        budget_s: u32,
    },
    Ui {
        cap: Option<McpCap>,
        request: UiRequest,
    },
    UiHost,
    UiAnswer {
        call: u64,
        result: Result<UiReply, UiError>,
    },
    Session {
        call: SessionCall,
    },
    Settings {
        call: SettingsCall,
    },
    Editor {
        call: EditorCall,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ServerMsg {
    Welcome {
        protocol: u32,
        daemon_pid: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        build: Option<String>,
        #[serde(default)]
        busy: bool,
    },
    Response {
        id: RequestId,
        result: Result<Reply, IpcError>,
    },
    Event {
        sub: SubId,
        event: Event,
    },
    /// A live terminal output chunk. `seq` is the absolute sequence of the first byte.
    TermData {
        /// Connection-local terminal subscription.
        sub: SubId,
        terminal: TermId,
        seq: u64,
        data: TermBytes,
    },
    /// A terminal subscription fell behind and was dropped; subscribe again for a fresh snapshot.
    TermDropped {
        sub: SubId,
        terminal: TermId,
    },
    /// An ephemeral browser push. Frames, console lines and network rows never enter the
    /// durable hub; durable browser facts are ordinary hub events instead.
    Browser {
        sub: SubId,
        tab: TabId,
        push: BrowserPush,
    },
    UiCall {
        sub: SubId,
        call: u64,
        request: UiCall,
    },
    Bye {
        reason: IpcError,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "r", rename_all = "snake_case")]
pub enum Reply {
    Pong,
    Status(DaemonStatus),
    Published {
        seq: EventSeq,
    },
    Subscribed {
        sub: SubId,
    },
    Unsubscribed,
    Project {
        project: Project,
        /// Current git branch, when the root is a git repository.
        branch: Option<String>,
    },
    Projects {
        /// Most recently used first.
        projects: Vec<Project>,
    },
    Sessions {
        /// Session rows, oldest first.
        sessions: Vec<SessionRow>,
    },
    SessionCreated {
        session: SessionRow,
    },
    SessionUpdated {
        session: SessionRow,
    },
    SessionDeleted,
    /// Answer to `Engines` and `SetModelUpdates`.
    Engines {
        /// Engine rows in registry order.
        engines: Vec<EngineInfo>,
        #[serde(default = "switch_on")]
        model_updates: bool,
    },
    TurnStarted {
        turn: TurnId,
    },
    TurnInterrupted,
    Rewound,
    Repo(RepoReply),
    Index {
        reply: IndexResponse,
    },
    ShuttingDown,
    Heads {
        /// The head-service reply. It is nested under a field because both enums use the
        /// same internal `r` tag; tuple embedding would write two colliding tags.
        reply: HeadReply,
    },
    Term {
        reply: TermReply,
    },
    Browser {
        reply: BrowserResponse,
    },
    Act {
        result: Result<ActOutcome, SurfaceError>,
    },
    Read {
        result: Result<ReadOutcome, SurfaceError>,
    },
    Waited {
        result: Result<WaitOutcome, SurfaceError>,
    },
    Ui {
        result: Result<UiReply, UiError>,
    },
    UiHosting {
        sub: SubId,
    },
    UiAnswered,
    Session {
        reply: SessionReply,
    },
    Settings {
        reply: SettingsReply,
    },
    Editor {
        reply: EditorReply,
    },
}

fn switch_on() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub pid: u32,
    pub started_at_ms: UnixMs,
    pub data_dir: PathBuf,
    pub schema_version: u32,
    pub clients: u32,
    pub last_seq: Option<EventSeq>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{code:?}: {message}")]
pub struct IpcError {
    pub code: IpcErrorCode,
    /// Human-readable detail; never contains the token.
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpcErrorCode {
    BadToken,
    BadProtocol,
    HelloRequired,
    FrameTooLarge,
    BadRequest,
    Store,
    /// The session already has a running turn.
    SessionBusy,
    NoSuchSession,
    /// The requested engine is not installed or configured.
    NoEngine,
    BadInput,
    /// The head service refused the call before changing anything.
    HeadRefused,
    /// The head does not exist or is not visible to the actor.
    NoSuchHead,
    /// Pair lookup or role binding failed.
    PairError,
    Internal,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::{AgentOrigin, AgentState, ConfigOption, ConfigValue};
    use crate::agent::{AgentMode, EffortLevel, ModelId, SessionSettings, SessionStatus};
    use crate::ipc_settings::SettingsError;
    use crate::{Project, ProjectId, Session, Topic};

    fn event() -> NewEvent {
        NewEvent {
            topic: Topic::project(ProjectId(1)),
            kind: "note".into(),
            payload: serde_json::json!({"k": 1}),
        }
    }

    fn start_turn() -> StartTurn {
        StartTurn {
            session: SessionId(7),
            prompt: "fix the failing test".into(),
            mode: AgentMode::Build,
            engine: EngineKind::Claude,
            model: Some(ModelId::try_from("sonnet").unwrap_or_else(|_| unreachable!())),
            effort: Some(EffortLevel::try_from("high").unwrap_or_else(|_| unreachable!())),
            attachments: vec![PathBuf::from("src/main.rs")],
            approves_plan: None,
            acp: None,
        }
    }

    fn project() -> Project {
        Project {
            id: ProjectId(1),
            root: PathBuf::from("project"),
            name: "project".into(),
            created_at_ms: 50,
        }
    }

    fn session_row() -> SessionRow {
        SessionRow {
            session: Session {
                id: SessionId(7),
                project: ProjectId(1),
                title: "fix the failing test".into(),
                created_at_ms: 100,
            },
            status: SessionStatus::Idle,
            last_active_ms: 200,
            checkpoint: Some(1),
            settings: SessionSettings::default(),
        }
    }

    fn ui_target(s: &str) -> crate::ui_drive::UiTarget {
        s.parse().unwrap_or_else(|_| unreachable!())
    }

    fn agent(id: &str) -> AgentId {
        AgentId::try_from(id).unwrap_or_else(|err| panic!("{id}: {err}"))
    }

    fn acp_engine() -> EngineInfo {
        EngineInfo {
            kind: EngineKind::Acp,
            command: "opencode".into(),
            installed: true,
            version: Some("2.2.5".into()),
            capabilities: capabilities(),
            model_choices: Vec::new(),
            models: Vec::new(),
            models_source: Some(ModelSource::Engine),
            acp: Some(AcpAgentInfo {
                agent: agent("opencode"),
                name: "OpenCode".into(),
                origin: AgentOrigin::Registry,
                state: AgentState::NotSignedIn {
                    methods: vec!["opencode-login".into()],
                },
                options: vec![ConfigOption {
                    id: "mode".into(),
                    name: "Mode".into(),
                    category: Some("mode".into()),
                    current: "build".into(),
                    values: vec![ConfigValue {
                        value: "plan".into(),
                        name: "Plan".into(),
                        description: None,
                    }],
                }],
                options_read_at_ms: Some(3000),
                website: None,
            }),
        }
    }

    fn capabilities() -> Capabilities {
        Capabilities {
            streaming_text: true,
            thinking: true,
            tool_calls: true,
            usage: true,
            exact_cost: true,
            resume: true,
            plan_usage: false,
            effort: true,
        }
    }

    #[test]
    fn hello_debug_redacts_the_token() {
        let hello = ClientMsg::Hello {
            token: "s3cret-token-value".into(),
            protocol: PROTOCOL_VERSION,
            client: "test".into(),
            build: None,
        };
        let text = format!("{hello:?} {hello:#?}");
        assert!(!text.contains("s3cret-token-value"), "{text}");
        assert!(text.contains("redacted"));
    }

    #[test]
    fn client_messages_snapshot() {
        let msgs = vec![
            ClientMsg::Hello {
                token: "sample-token".into(),
                protocol: PROTOCOL_VERSION,
                client: "test".into(),
                build: Some("1a2b-3c4d".into()),
            },
            ClientMsg::Request {
                id: 1,
                req: Request::Ping,
            },
            ClientMsg::Request {
                id: 2,
                req: Request::Publish { event: event() },
            },
            ClientMsg::Request {
                id: 3,
                req: Request::Subscribe {
                    after: Some(EventSeq(5)),
                    topic: None,
                },
            },
            ClientMsg::Request {
                id: 4,
                req: Request::Unsubscribe { sub: 7 },
            },
            ClientMsg::Request {
                id: 5,
                req: Request::OpenProject {
                    root: PathBuf::from("project"),
                },
            },
            ClientMsg::Request {
                id: 6,
                req: Request::ListSessions {
                    project: ProjectId(1),
                },
            },
            ClientMsg::Request {
                id: 7,
                req: Request::CreateSession {
                    project: ProjectId(1),
                },
            },
            ClientMsg::Request {
                id: 8,
                req: Request::UpdateSession {
                    session: SessionId(7),
                    patch: SessionPatch {
                        title: Some("rename".into()),
                        settings: None,
                    },
                },
            },
            ClientMsg::Request {
                id: 9,
                req: Request::DeleteSession {
                    session: SessionId(7),
                },
            },
            ClientMsg::Request {
                id: 10,
                req: Request::Engines,
            },
            ClientMsg::Request {
                id: 10,
                req: Request::SetModelUpdates { on: false },
            },
            ClientMsg::Request {
                id: 11,
                req: Request::StartTurn(start_turn()),
            },
            ClientMsg::Request {
                id: 12,
                req: Request::InterruptTurn { turn: TurnId(3) },
            },
            ClientMsg::Request {
                id: 13,
                req: Request::Rewind {
                    session: SessionId(7),
                    checkpoint: 1,
                },
            },
            ClientMsg::Request {
                id: 14,
                req: Request::Shutdown,
            },
            ClientMsg::Request {
                id: 15,
                req: Request::Heads {
                    cap: Some(McpCap::try_from("0123456789abcdef0123456789abcdef").unwrap()),
                    lead: None,
                    call: HeadCall::List,
                },
            },
            ClientMsg::Request {
                id: 16,
                req: Request::Heads {
                    cap: None,
                    lead: Some(SessionId(7)),
                    call: HeadCall::Interrupt {
                        head: crate::hydra::HeadId(2),
                    },
                },
            },
            ClientMsg::Request {
                id: 17,
                req: Request::Repo(crate::ipc_repo::RepoRequest::Status {
                    project: ProjectId(1),
                }),
            },
            ClientMsg::Request {
                id: 18,
                req: Request::Index {
                    cap: None,
                    call: IndexCall::Explore {
                        query: crate::index::ExploreQuery::new("index owner")
                            .unwrap_or_else(|err| panic!("{err}")),
                    },
                },
            },
            ClientMsg::Request {
                id: 19,
                req: Request::ListProjects,
            },
            ClientMsg::Request {
                id: 20,
                req: Request::ReadAgentOptions {
                    agent: agent("opencode"),
                    project: Some(ProjectId(1)),
                },
            },
            ClientMsg::Request {
                id: 21,
                req: Request::AddAgent {
                    agent: UserAgent {
                        name: "My agent".into(),
                        command: "my-agent".into(),
                        args: vec!["acp".into()],
                    },
                },
            },
            ClientMsg::Request {
                id: 22,
                req: Request::RemoveAgent {
                    agent: agent("user-my-agent"),
                },
            },
            ClientMsg::Request {
                id: 23,
                req: Request::Act {
                    cap: Some(McpCap::try_from("0123456789abcdef0123456789abcdef").unwrap()),
                    action: "session.create".into(),
                    input: serde_json::json!({}),
                },
            },
            ClientMsg::Request {
                id: 24,
                req: Request::Read {
                    cap: None,
                    resource: "sessions".into(),
                    params: serde_json::json!({"project": 1, "limit": 5}),
                },
            },
            ClientMsg::Request {
                id: 25,
                req: Request::Wait {
                    cap: None,
                    topics: vec!["session.turn.ended".into()],
                    session: Some(SessionId(7)),
                    budget_s: 30,
                },
            },
            ClientMsg::Request {
                id: 26,
                req: Request::Ui {
                    cap: None,
                    request: crate::ui_drive::UiRequest::Click {
                        target: ui_target("composer.send"),
                        double: false,
                        secondary: false,
                    },
                },
            },
            ClientMsg::Request {
                id: 27,
                req: Request::UiHost,
            },
            ClientMsg::Request {
                id: 28,
                req: Request::UiAnswer {
                    call: 5,
                    result: Err(crate::ui_drive::UiError::Protected {
                        what: "title.window.close".into(),
                    }),
                },
            },
            ClientMsg::Request {
                id: 29,
                req: Request::Session {
                    call: SessionCall::Compact {
                        session: SessionId(7),
                        keep_turns: 2,
                        then: Some("carry on".into()),
                    },
                },
            },
            ClientMsg::Request {
                id: 30,
                req: Request::Settings {
                    call: SettingsCall::Read {
                        project: ProjectId(1),
                    },
                },
            },
            ClientMsg::Request {
                id: 31,
                req: Request::Editor {
                    call: EditorCall::Open {
                        project: ProjectId(1),
                        path: "src/main.rs".into(),
                        line: Some(12),
                    },
                },
            },
        ];
        insta::assert_json_snapshot!(msgs);
    }

    #[test]
    fn welcome_without_build_still_parses() {
        let msg: ServerMsg =
            serde_json::from_str(r#"{"t":"welcome","protocol":19,"daemon_pid":7}"#).unwrap();
        assert_eq!(
            msg,
            ServerMsg::Welcome {
                protocol: 19,
                daemon_pid: 7,
                build: None,
                busy: false,
            }
        );
        let hello: ClientMsg =
            serde_json::from_str(r#"{"t":"hello","token":"x","protocol":19,"client":"c"}"#)
                .unwrap();
        assert!(matches!(hello, ClientMsg::Hello { build: None, .. }));
    }

    #[test]
    fn server_messages_snapshot() {
        let msgs = vec![
            ServerMsg::Welcome {
                protocol: PROTOCOL_VERSION,
                daemon_pid: 42,
                build: Some("1a2b-3c4d".into()),
                busy: false,
            },
            ServerMsg::Response {
                id: 1,
                result: Ok(Reply::Pong),
            },
            ServerMsg::Response {
                id: 2,
                result: Ok(Reply::Status(DaemonStatus {
                    pid: 42,
                    started_at_ms: 1000,
                    data_dir: PathBuf::from("data"),
                    schema_version: 3,
                    clients: 1,
                    last_seq: Some(EventSeq(3)),
                })),
            },
            ServerMsg::Response {
                id: 3,
                result: Err(IpcError {
                    code: IpcErrorCode::BadRequest,
                    message: "nope".into(),
                }),
            },
            ServerMsg::Response {
                id: 4,
                result: Ok(Reply::Project {
                    project: project(),
                    branch: Some("main".into()),
                }),
            },
            ServerMsg::Response {
                id: 5,
                result: Ok(Reply::Sessions {
                    sessions: vec![session_row()],
                }),
            },
            ServerMsg::Response {
                id: 6,
                result: Ok(Reply::SessionCreated {
                    session: session_row(),
                }),
            },
            ServerMsg::Response {
                id: 7,
                result: Ok(Reply::SessionUpdated {
                    session: session_row(),
                }),
            },
            ServerMsg::Response {
                id: 8,
                result: Ok(Reply::SessionDeleted),
            },
            ServerMsg::Response {
                id: 9,
                result: Ok(Reply::Engines {
                    engines: vec![
                        EngineInfo {
                            kind: EngineKind::Claude,
                            command: "claude".into(),
                            installed: true,
                            version: Some("2.1.280".into()),
                            capabilities: capabilities(),
                            models: Vec::new(),
                            models_source: None,
                            model_choices: vec![
                                ModelChoice::Default,
                                ModelChoice::Model {
                                    model: ModelId::try_from("sonnet")
                                        .unwrap_or_else(|_| unreachable!()),
                                },
                                ModelChoice::Custom,
                            ],
                            acp: None,
                        },
                        acp_engine(),
                    ],
                    model_updates: true,
                }),
            },
            ServerMsg::Response {
                id: 10,
                result: Ok(Reply::TurnStarted { turn: TurnId(3) }),
            },
            ServerMsg::Response {
                id: 11,
                result: Ok(Reply::TurnInterrupted),
            },
            ServerMsg::Response {
                id: 12,
                result: Ok(Reply::Rewound),
            },
            ServerMsg::Event {
                sub: 7,
                event: Event {
                    seq: EventSeq(9),
                    at_ms: 2000,
                    topic: Topic::daemon(),
                    kind: "note".into(),
                    payload: serde_json::Value::Null,
                },
            },
            ServerMsg::Response {
                id: 13,
                result: Ok(Reply::Heads {
                    reply: HeadReply::Opened,
                }),
            },
            ServerMsg::Response {
                id: 14,
                result: Ok(Reply::Repo(crate::ipc_repo::RepoReply {
                    result: Ok(crate::ipc_repo::RepoOutcome::Status(
                        crate::ipc_repo::RepoStatus {
                            branch: Some("main".into()),
                            head: Some("abc123".into()),
                            ahead: 1,
                            behind: 2,
                            entries: Vec::new(),
                        },
                    )),
                })),
            },
            ServerMsg::Response {
                id: 15,
                result: Ok(Reply::Index {
                    reply: IndexResponse {
                        result: Ok(crate::index::IndexReply::Explored {
                            explored: crate::index::Explored::new("answer", false),
                        }),
                    },
                }),
            },
            ServerMsg::Response {
                id: 16,
                result: Ok(Reply::Browser {
                    reply: crate::ipc_browser::BrowserResponse {
                        result: Ok(crate::ipc_browser::BrowserServiceReply::Subscribed { sub: 8 }),
                    },
                }),
            },
            ServerMsg::Browser {
                sub: 8,
                tab: TabId(4),
                push: BrowserPush::Page {
                    url: "https://example.com".into(),
                    title: "Example".into(),
                    loading: false,
                    can_back: true,
                    control: crate::browser::Control::Agent,
                    device: crate::browser::DevicePreset::Desktop,
                    steer_read_at: None,
                },
            },
            ServerMsg::Browser {
                sub: 9,
                tab: TabId(5),
                push: BrowserPush::OpenView {
                    tab: TabId(5),
                    owner: crate::browser::TabOwner::Agent {
                        session: SessionId(3),
                    },
                    profile: PathBuf::from("project/.forge/browser/agents/3"),
                    url: "about:blank#forge-tab-5".into(),
                },
            },
            ServerMsg::Browser {
                sub: 9,
                tab: TabId(5),
                push: BrowserPush::CloseView { tab: TabId(5) },
            },
            ServerMsg::Bye {
                reason: IpcError {
                    code: IpcErrorCode::BadToken,
                    message: "bad token".into(),
                },
            },
            ServerMsg::Response {
                id: 19,
                result: Ok(Reply::Projects {
                    projects: vec![project()],
                }),
            },
            ServerMsg::Response {
                id: 20,
                result: Ok(Reply::Act {
                    result: Ok(crate::surface::ActOutcome {
                        text: "created session #8 in project 1 (idle, claude default)".into(),
                        data: serde_json::json!({"session": 8, "project": 1}),
                        undo: None,
                    }),
                }),
            },
            ServerMsg::Response {
                id: 21,
                result: Ok(Reply::Read {
                    result: Err(crate::surface::SurfaceError {
                        code: crate::surface::SurfaceErrorCode::UnknownResource,
                        message: "no resource `sesions`".into(),
                        valid: vec!["sessions".into()],
                        example: None,
                        next: Some("call forge_find to list ids".into()),
                    }),
                }),
            },
            ServerMsg::Response {
                id: 22,
                result: Ok(Reply::Waited {
                    result: Ok(crate::surface::WaitOutcome {
                        lines: vec!["session #7 turn #3 ended · completed".into()],
                        timed_out: false,
                        rev: 12,
                    }),
                }),
            },
            ServerMsg::Response {
                id: 23,
                result: Ok(Reply::Ui {
                    result: Ok(crate::ui_drive::UiReply::Shot {
                        png: vec![137, 80, 78, 71],
                        width: 2,
                        height: 1,
                    }),
                }),
            },
            ServerMsg::Response {
                id: 24,
                result: Ok(Reply::UiHosting { sub: 4 }),
            },
            ServerMsg::Response {
                id: 25,
                result: Ok(Reply::UiAnswered),
            },
            ServerMsg::UiCall {
                sub: 4,
                call: 5,
                request: crate::ui_drive::UiCall {
                    project: Some(ProjectId(1)),
                    request: crate::ui_drive::UiRequest::WaitFor {
                        condition: crate::ui_drive::UiCondition::Gone(ui_target("n3")),
                        timeout_s: 10,
                    },
                },
            },
            ServerMsg::Response {
                id: 26,
                result: Ok(Reply::Session {
                    reply: SessionReply::CompactQueued {
                        session: SessionId(7),
                        followup: true,
                    },
                }),
            },
            ServerMsg::Response {
                id: 27,
                result: Ok(Reply::Settings {
                    reply: SettingsReply::Refused(SettingsError::PeopleOnly {
                        key: "workspace.grant".into(),
                        why: "security setting".into(),
                    }),
                }),
            },
            ServerMsg::Response {
                id: 28,
                result: Ok(Reply::Editor {
                    reply: EditorReply::Asked {
                        event: EventSeq(40),
                    },
                }),
            },
        ];
        insta::assert_json_snapshot!(msgs);
    }

    fn wire_round_trip(req: Request, reply: Reply) {
        let msg = ClientMsg::Request { id: 1, req };
        let line = serde_json::to_string(&msg).unwrap_or_else(|err| panic!("{err}"));
        assert!(!line.contains('\n'));
        assert_eq!(
            serde_json::from_str::<ClientMsg>(&line).ok().as_ref(),
            Some(&msg),
            "{line}"
        );
        let msg = ServerMsg::Response {
            id: 1,
            result: Ok(reply),
        };
        let line = serde_json::to_string(&msg).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            serde_json::from_str::<ServerMsg>(&line).ok().as_ref(),
            Some(&msg),
            "{line}"
        );
    }

    #[test]
    fn session_call_settings_call_editor_call_cross_the_wire() {
        use crate::ipc_session::{
            ContextTurn, ContextView, HandoffSpec, LinkKind, SessionError, SessionLink, ToolTally,
            TranscriptPage, TranscriptTurn,
        };
        use crate::ipc_settings::{SettingSet, SettingSource, SettingValue, SettingsLayer};
        use crate::ledger::{Ledger, LedgerPatch, LedgerView};

        let view = LedgerView {
            session: SessionId(7),
            rev: 3,
            updated_ms: 900,
            ledger: Ledger {
                goal: "ship N0".into(),
                phase: "build".into(),
                phase_reason: Some("plan approved".into()),
                next: "wire tests".into(),
                decisions: vec!["protocol 18".into()],
                questions: Vec::new(),
                files: vec!["crates/forge-core/src/ipc.rs".into()],
                tried: Vec::new(),
            },
        };
        let session = |call| Request::Session { call };
        let reply = |reply| Reply::Session { reply };
        let cases = [
            (
                session(SessionCall::Transcript {
                    session: SessionId(7),
                    before: Some(9),
                    turns: 5,
                    full_turn: None,
                }),
                reply(SessionReply::Transcript(TranscriptPage {
                    session: SessionId(7),
                    title: "fix the failing test".into(),
                    total_turns: 9,
                    links: vec![SessionLink {
                        from: SessionId(7),
                        to: SessionId(8),
                        kind: LinkKind::Handoff,
                        at_ms: 1000,
                    }],
                    turns: vec![TranscriptTurn {
                        n: 8,
                        mode: AgentMode::Build,
                        engine: "claude".into(),
                        prompt: "fix it".into(),
                        answer: "fixed".into(),
                        tools: vec![ToolTally {
                            name: "Edit".into(),
                            calls: 2,
                            failed: 1,
                        }],
                        outcome: Some(crate::engine::TurnEnd::Completed { exit_code: Some(0) }),
                        input_tokens: Some(100),
                        output_tokens: None,
                        started_ms: 800,
                    }],
                })),
            ),
            (
                session(SessionCall::Context {
                    session: SessionId(7),
                }),
                reply(SessionReply::Context(ContextView {
                    session: SessionId(7),
                    engine: "codex".into(),
                    window: None,
                    used: None,
                    epoch: 4,
                    turns: vec![ContextTurn {
                        n: 5,
                        context: None,
                        input: Some(10),
                        output: Some(2),
                    }],
                    ledger_rev: Some(3),
                    compact_at_pct: 70,
                    compact_pending: false,
                })),
            ),
            (
                session(SessionCall::Ledger {
                    session: SessionId(7),
                }),
                reply(SessionReply::Ledger(None)),
            ),
            (
                session(SessionCall::Ledger {
                    session: SessionId(7),
                }),
                reply(SessionReply::Ledger(Some(view.clone()))),
            ),
            (
                session(SessionCall::PatchLedger {
                    session: SessionId(7),
                    rev: Some(2),
                    patch: LedgerPatch {
                        phase: Some("review".into()),
                        reason: Some("tests pass".into()),
                        resolve_questions: vec![1],
                        ..LedgerPatch::default()
                    },
                }),
                reply(SessionReply::LedgerPatched { view, dropped: 1 }),
            ),
            (
                session(SessionCall::Handoff(HandoffSpec {
                    from: SessionId(7),
                    to: None,
                    brief: Some("finish: create DONE.txt".into()),
                    engine: Some(EngineKind::Acp),
                    agent: Some(agent("opencode")),
                    model: Some(ModelId::try_from("sonnet").unwrap_or_else(|_| unreachable!())),
                    mode: Some(AgentMode::Plan),
                    title: None,
                })),
                reply(SessionReply::HandedOff {
                    to: SessionId(8),
                    created: true,
                    turn: Some(TurnId(30)),
                }),
            ),
            (
                session(SessionCall::Compact {
                    session: SessionId(7),
                    keep_turns: 0,
                    then: None,
                }),
                reply(SessionReply::Refused(SessionError::Busy(
                    "a turn is running".into(),
                ))),
            ),
            (
                session(SessionCall::Fork {
                    session: SessionId(7),
                    title: Some("try b".into()),
                    brief: None,
                }),
                reply(SessionReply::Forked {
                    to: SessionId(9),
                    turn: None,
                }),
            ),
            (
                session(SessionCall::Fork {
                    session: SessionId(7),
                    title: None,
                    brief: None,
                }),
                reply(SessionReply::Refused(SessionError::Stale { current: 4 })),
            ),
            (
                Request::Settings {
                    call: SettingsCall::Read {
                        project: ProjectId(1),
                    },
                },
                Reply::Settings {
                    reply: SettingsReply::View(crate::ipc_settings::SettingsView {
                        project: ProjectId(1),
                        rev: 13,
                        rows: vec![SettingValue {
                            key: "dev.command".into(),
                            value: serde_json::json!("cargo run"),
                            source: SettingSource::Project,
                            security: false,
                            live: false,
                            rev: 13,
                        }],
                    }),
                },
            ),
            (
                Request::Settings {
                    call: SettingsCall::Set(SettingSet {
                        project: ProjectId(1),
                        layer: SettingsLayer::Project,
                        key: "dev.command".into(),
                        value: None,
                        rev: Some(13),
                    }),
                },
                Reply::Settings {
                    reply: SettingsReply::Set {
                        key: "dev.command".into(),
                        old: Some(serde_json::json!("cargo run")),
                        new: None,
                        rev: 14,
                    },
                },
            ),
            (
                Request::Settings {
                    call: SettingsCall::Read {
                        project: ProjectId(1),
                    },
                },
                Reply::Settings {
                    reply: SettingsReply::Refused(SettingsError::UnknownKey {
                        key: "dev.comand".into(),
                        known: vec!["dev.command".into()],
                    }),
                },
            ),
            (
                Request::Editor {
                    call: EditorCall::Open {
                        project: ProjectId(1),
                        path: "src/lib.rs".into(),
                        line: None,
                    },
                },
                Reply::Editor {
                    reply: EditorReply::Asked { event: EventSeq(3) },
                },
            ),
        ];
        for (req, reply) in cases {
            wire_round_trip(req, reply);
        }
    }

    #[test]
    fn ipc_start_turn_rejects_bad_model() {
        let msg = ClientMsg::Request {
            id: 11,
            req: Request::StartTurn(start_turn()),
        };
        let json = serde_json::to_string(&msg).unwrap_or_default();
        assert!(json.contains("\"model\":\"sonnet\""), "{json}");

        for bad_model in ["-sonnet", "bad\\nmodel"] {
            let bad = json.replacen(
                "\"model\":\"sonnet\"",
                &format!("\"model\":\"{bad_model}\""),
                1,
            );
            let parsed = serde_json::from_str::<ClientMsg>(&bad);
            assert!(parsed.is_err(), "{bad_model} must not cross IPC");
        }

        let parsed = serde_json::from_str::<ClientMsg>(&json);
        assert!(parsed.is_ok(), "the valid start turn must round-trip");
    }

    #[test]
    fn messages_round_trip() {
        let msg = ClientMsg::Request {
            id: 9,
            req: Request::Publish { event: event() },
        };
        let line = serde_json::to_string(&msg).unwrap();
        assert!(!line.contains('\n'));
        assert_eq!(serde_json::from_str::<ClientMsg>(&line).unwrap(), msg);

        let reply = ServerMsg::Response {
            id: 1,
            result: Ok(Reply::Published { seq: EventSeq(2) }),
        };
        let line = serde_json::to_string(&reply).unwrap();
        assert_eq!(serde_json::from_str::<ServerMsg>(&line).unwrap(), reply);

        let heads = ServerMsg::Response {
            id: 2,
            result: Ok(Reply::Heads {
                reply: HeadReply::Opened,
            }),
        };
        let line = serde_json::to_string(&heads).unwrap();
        assert_eq!(serde_json::from_str::<ServerMsg>(&line).unwrap(), heads);
    }

    #[test]
    fn ui_messages_cross_the_wire() {
        let call = crate::ui_drive::UiCall {
            project: Some(ProjectId(2)),
            request: crate::ui_drive::UiRequest::Type {
                target: Some(ui_target("composer")),
                text: "hi".into(),
                submit: false,
            },
        };
        let client = [
            ClientMsg::Request {
                id: 1,
                req: Request::Ui {
                    cap: None,
                    request: call.request.clone(),
                },
            },
            ClientMsg::Request {
                id: 2,
                req: Request::UiHost,
            },
            ClientMsg::Request {
                id: 3,
                req: Request::UiAnswer {
                    call: 9,
                    result: Err(crate::ui_drive::UiError::NoWindow),
                },
            },
        ];
        for msg in client {
            let line = serde_json::to_string(&msg).unwrap();
            assert!(!line.contains('\n'));
            assert_eq!(serde_json::from_str::<ClientMsg>(&line).unwrap(), msg);
        }
        let server = [
            ServerMsg::UiCall {
                sub: 1,
                call: 9,
                request: call,
            },
            ServerMsg::Response {
                id: 1,
                result: Ok(Reply::Ui {
                    result: Err(crate::ui_drive::UiError::TakenOver),
                }),
            },
            ServerMsg::Response {
                id: 2,
                result: Ok(Reply::UiHosting { sub: 1 }),
            },
            ServerMsg::Response {
                id: 3,
                result: Ok(Reply::UiAnswered),
            },
        ];
        for msg in server {
            let line = serde_json::to_string(&msg).unwrap();
            assert_eq!(serde_json::from_str::<ServerMsg>(&line).unwrap(), msg);
        }
    }
}
