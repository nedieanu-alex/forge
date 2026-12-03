//! Wire types for the UI <-> daemon connection. Frames are NDJSON, one message per line.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::agent::{ModelChoice, SessionPatch, SessionRow, StartTurn, TurnId};
use crate::browser::{BrowserPush, TabId};
use crate::engine::{Capabilities, EngineKind};
use crate::hydra::{HeadCall, HeadReply, McpCap};
use crate::index::IndexCall;
use crate::ipc_browser::{BrowserRequest, BrowserResponse};
use crate::ipc_index::IndexResponse;
use crate::ipc_repo::{RepoReply, RepoRequest};
use crate::ipc_term::{TermBytes, TermId, TermReply, TermRequest};
use crate::{Event, EventSeq, NewEvent, Project, ProjectId, SessionId, Topic, UnixMs};

/// Version of this protocol; the daemon rejects a different one.
pub const PROTOCOL_VERSION: u32 = 10;
/// Longest allowed frame (one line), in bytes.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;
/// How long a new connection has to send `Hello`.
pub const HELLO_TIMEOUT_MS: u64 = 2_000;

/// Client-chosen id that pairs a response with its request.
pub type RequestId = u64;
/// Daemon-chosen id of one subscription.
pub type SubId = u64;

/// One engine row offered to the composer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineInfo {
    /// Which engine.
    pub kind: EngineKind,
    /// Command name, for example `claude`.
    pub command: String,
    /// Whether the CLI was detected or the backend is configured.
    pub installed: bool,
    /// Detected version, when known.
    pub version: Option<String>,
    /// What the engine can report or do.
    pub capabilities: Capabilities,
    /// Model rows the picker shows.
    pub model_choices: Vec<ModelChoice>,
}

/// A message from a client to the daemon.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ClientMsg {
    /// First frame of every connection.
    Hello {
        /// The secret from `<data>/ipc/token`.
        token: String,
        /// The protocol the client speaks.
        protocol: u32,
        /// Who is connecting, for logs.
        client: String,
    },
    /// A request; answered by one `ServerMsg::Response`.
    Request {
        /// Pairs the response with this request.
        id: RequestId,
        /// What is asked.
        req: Request,
    },
}

// Hand-written so the Hello token never reaches a log through `{:?}`.
impl std::fmt::Debug for ClientMsg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientMsg::Hello {
                protocol, client, ..
            } => f
                .debug_struct("Hello")
                .field("token", &"<redacted>")
                .field("protocol", protocol)
                .field("client", client)
                .finish(),
            ClientMsg::Request { id, req } => f
                .debug_struct("Request")
                .field("id", id)
                .field("req", req)
                .finish(),
        }
    }
}

/// What a client can ask.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Liveness check.
    Ping,
    /// Daemon status.
    Status,
    /// Append an event and broadcast it.
    Publish {
        /// The event to publish.
        event: NewEvent,
    },
    /// Replay events after `after`, then stream live ones.
    Subscribe {
        /// Last seq the client has seen; `None` replays everything.
        after: Option<EventSeq>,
        /// Only this topic; `None` means all.
        topic: Option<Topic>,
    },
    /// Stop a subscription.
    Unsubscribe {
        /// The subscription to stop.
        sub: SubId,
    },
    /// Open or create a project by root folder.
    OpenProject {
        /// Absolute project folder.
        root: PathBuf,
    },
    /// Known projects whose folder still exists, most recently used first.
    ListProjects,
    /// List the sessions of one project.
    ListSessions {
        /// The project.
        project: ProjectId,
    },
    /// Create a session in one project.
    CreateSession {
        /// The project.
        project: ProjectId,
    },
    /// Update a session title or settings.
    UpdateSession {
        /// The session.
        session: SessionId,
        /// The patch to apply.
        patch: SessionPatch,
    },
    /// Delete a session, its turns and its event references.
    DeleteSession {
        /// The session.
        session: SessionId,
    },
    /// List engine CLI detections, capabilities and model choices.
    Engines,
    /// Start one agent turn.
    StartTurn(StartTurn),
    /// Interrupt a running turn. Interrupt is idempotent.
    InterruptTurn {
        /// The turn.
        turn: TurnId,
    },
    /// Rewind a session's files to a checkpoint.
    Rewind {
        /// The session.
        session: SessionId,
        /// Checkpoint number.
        checkpoint: u32,
    },
    /// One source-control repository operation.
    Repo(RepoRequest),
    /// One code-index operation. MCP explore calls carry their turn capability;
    /// user-actor CLI and UI calls pass none.
    Index {
        /// Turn-scoped capability for agent explore calls.
        cap: Option<McpCap>,
        /// Index operation.
        call: IndexCall,
    },
    /// Ask the daemon to exit.
    Shutdown,
    /// One Hydra head-service call. `cap` identifies a lead turn through the MCP
    /// server; without a cap the UI acts as the user and `lead` is required.
    Heads {
        /// Turn-scoped lead capability. Mutually exclusive with `lead`.
        cap: Option<McpCap>,
        /// Lead session for user-actor calls.
        lead: Option<SessionId>,
        /// The call.
        call: HeadCall,
    },
    /// One terminal request.
    Term {
        /// The terminal request.
        request: TermRequest,
    },
    /// One browser request. `cap` identifies an agent turn through the MCP server;
    /// without a cap the UI acts as the user.
    Browser {
        /// Turn-scoped capability for agent browser calls.
        cap: Option<McpCap>,
        /// The browser request.
        request: BrowserRequest,
    },
}

/// A message from the daemon to a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ServerMsg {
    /// Answer to an accepted `Hello`.
    Welcome {
        /// The protocol the daemon speaks.
        protocol: u32,
        /// The daemon's process id.
        daemon_pid: u32,
    },
    /// Answer to one request.
    Response {
        /// The request this answers.
        id: RequestId,
        /// Success or failure.
        result: Result<Reply, IpcError>,
    },
    /// A streamed event for a subscription.
    Event {
        /// The subscription it belongs to.
        sub: SubId,
        /// The event.
        event: Event,
    },
    /// A live terminal output chunk. `seq` is the absolute sequence of the first byte.
    TermData {
        /// Connection-local terminal subscription.
        sub: SubId,
        /// Terminal id.
        terminal: TermId,
        /// First absolute byte sequence in `data`.
        seq: u64,
        /// Output bytes.
        data: TermBytes,
    },
    /// A terminal subscription fell behind and was dropped; subscribe again for a fresh snapshot.
    TermDropped {
        /// Connection-local terminal subscription.
        sub: SubId,
        /// Terminal id.
        terminal: TermId,
    },
    /// An ephemeral browser push. Frames, console lines and network rows never enter the
    /// durable hub; durable browser facts are ordinary hub events instead.
    Browser {
        /// Connection-local browser subscription.
        sub: SubId,
        /// Tab the push belongs to.
        tab: TabId,
        /// Ephemeral payload.
        push: BrowserPush,
    },
    /// The daemon is closing this connection.
    Bye {
        /// Why.
        reason: IpcError,
    },
}

/// Successful answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "r", rename_all = "snake_case")]
pub enum Reply {
    /// Answer to `Ping`.
    Pong,
    /// Answer to `Status`.
    Status(DaemonStatus),
    /// Answer to `Publish`.
    Published {
        /// The sequence number given to the event.
        seq: EventSeq,
    },
    /// Answer to `Subscribe`.
    Subscribed {
        /// The new subscription's id.
        sub: SubId,
    },
    /// Answer to `Unsubscribe`.
    Unsubscribed,
    /// Answer to `OpenProject`.
    Project {
        /// The opened project.
        project: Project,
        /// Current git branch, when the root is a git repository.
        branch: Option<String>,
    },
    /// Answer to `ListProjects`.
    Projects {
        /// Most recently used first.
        projects: Vec<Project>,
    },
    /// Answer to `ListSessions`.
    Sessions {
        /// Session rows, oldest first.
        sessions: Vec<SessionRow>,
    },
    /// Answer to `CreateSession`.
    SessionCreated {
        /// The new session row.
        session: SessionRow,
    },
    /// Answer to `UpdateSession`.
    SessionUpdated {
        /// The updated session row.
        session: SessionRow,
    },
    /// Answer to `DeleteSession`.
    SessionDeleted,
    /// Answer to `Engines`.
    Engines {
        /// Engine rows in registry order.
        engines: Vec<EngineInfo>,
    },
    /// Answer to `StartTurn`.
    TurnStarted {
        /// The new turn id.
        turn: TurnId,
    },
    /// Answer to `InterruptTurn`.
    TurnInterrupted,
    /// Answer to `Rewind`.
    Rewound,
    /// Answer to `Repo`.
    Repo(RepoReply),
    /// Answer to `Index`.
    Index {
        /// The index reply envelope.
        reply: IndexResponse,
    },
    /// Answer to `Shutdown`.
    ShuttingDown,
    /// Answer to `Heads`.
    Heads {
        /// The head-service reply. It is nested under a field because both enums use the
        /// same internal `r` tag; tuple embedding would write two colliding tags.
        reply: HeadReply,
    },
    /// Answer to `Term`.
    Term {
        /// The terminal reply.
        reply: TermReply,
    },
    /// Answer to `Browser`.
    Browser {
        /// The browser reply envelope.
        reply: BrowserResponse,
    },
}

/// What `Status` reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonStatus {
    /// The daemon's process id.
    pub pid: u32,
    /// When the daemon started.
    pub started_at_ms: UnixMs,
    /// The data folder it serves.
    pub data_dir: PathBuf,
    /// Store schema version.
    pub schema_version: u32,
    /// Connected clients.
    pub clients: u32,
    /// Newest event seq, if any.
    pub last_seq: Option<EventSeq>,
}

/// A failure sent over the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{code:?}: {message}")]
pub struct IpcError {
    /// Machine-readable class.
    pub code: IpcErrorCode,
    /// Human-readable detail; never contains the token.
    pub message: String,
}

/// Classes of IPC failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpcErrorCode {
    /// The token did not match.
    BadToken,
    /// Protocol versions differ.
    BadProtocol,
    /// A request came before `Hello`.
    HelloRequired,
    /// A frame exceeded `MAX_FRAME_BYTES`.
    FrameTooLarge,
    /// The frame was not a valid message.
    BadRequest,
    /// The store failed.
    Store,
    /// The session already has a running turn.
    SessionBusy,
    /// The session does not exist.
    NoSuchSession,
    /// The requested engine is not installed or configured.
    NoEngine,
    /// A request value failed validation.
    BadInput,
    /// The head service refused the call before changing anything.
    HeadRefused,
    /// The head does not exist or is not visible to the actor.
    NoSuchHead,
    /// Pair lookup or role binding failed.
    PairError,
    /// Anything else.
    Internal,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{AgentMode, EffortLevel, ModelId, SessionSettings, SessionStatus};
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
        ];
        insta::assert_json_snapshot!(msgs);
    }

    #[test]
    fn server_messages_snapshot() {
        let msgs = vec![
            ServerMsg::Welcome {
                protocol: PROTOCOL_VERSION,
                daemon_pid: 42,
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
                    engines: vec![EngineInfo {
                        kind: EngineKind::Claude,
                        command: "claude".into(),
                        installed: true,
                        version: Some("2.1.280".into()),
                        capabilities: capabilities(),
                        model_choices: vec![
                            ModelChoice::Default,
                            ModelChoice::Model {
                                model: ModelId::try_from("sonnet")
                                    .unwrap_or_else(|_| unreachable!()),
                            },
                            ModelChoice::Custom,
                        ],
                    }],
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
        ];
        insta::assert_json_snapshot!(msgs);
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
}
