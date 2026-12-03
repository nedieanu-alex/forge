//! The UI-side agent bridge. Commands return at once; their results arrive through
//! [`AgentPort::drain_events`] so the UI thread never waits on IPC.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use forge_core::agent::{
    SessionPatch, SessionRow, SessionSettings, SessionStatus, StartTurn, TurnId,
};
use forge_core::ipc::EngineInfo;
use forge_core::{Event, Project, ProjectId, Session, SessionId, now_ms};

/// Most port events one frame may drain. The cap keeps a replay or a noisy turn from
/// monopolising the UI even when every individual event is cheap.
pub const DRAIN_MAX_EVENTS: usize = 256;

/// Correlates a command with its later outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PortCommandId(pub u64);

/// Which port operation a command asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortOperation {
    OpenProject,
    ListSessions,
    CreateSession,
    StartTurn,
    InterruptTurn,
    Rewind,
    Engines,
    UpdateSession,
    DeleteSession,
    LoadTranscript,
    /// Read the last opened project root from the store kv (on the link thread).
    LoadLastProject,
    /// Read one project's layout from the store kv.
    LoadProjectLayout,
    /// Write one project's layout to the store kv.
    SaveProjectLayout,
}

/// A successful command outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortOutcome {
    ProjectOpened {
        project: Project,
        branch: Option<String>,
    },
    SessionsListed {
        project: ProjectId,
        sessions: Vec<SessionRow>,
    },
    SessionCreated {
        session: SessionRow,
    },
    TurnStarted {
        turn: TurnId,
    },
    TurnInterrupted {
        turn: TurnId,
    },
    Rewound {
        session: SessionId,
        checkpoint: u32,
    },
    Engines {
        engines: Vec<EngineInfo>,
    },
    SessionUpdated {
        session: SessionRow,
    },
    /// Stored session-topic events, oldest first.
    TranscriptLoaded {
        session: SessionId,
        events: Vec<Event>,
    },
    /// The last opened project root, if the store kv holds one.
    LastProjectLoaded {
        root: Option<PathBuf>,
    },
    /// One project's serialized layout, if the store kv holds one.
    ProjectLayoutLoaded {
        root: PathBuf,
        json: Option<String>,
    },
    SessionDeleted {
        session: SessionId,
    },
}

/// Connection state of the port's daemon client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortConnection {
    Connecting,
    Connected { pid: u32 },
    Failed { message: String },
}

/// Something the UI can apply after a frame-bounded drain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortEvent {
    Connection(PortConnection),
    Command {
        id: PortCommandId,
        operation: PortOperation,
        result: Result<PortOutcome, String>,
    },
    /// A live daemon event from the subscribed stream.
    Daemon(Event),
}

/// What the agentic UI needs from the daemon. Every method is fire-and-forget.
pub trait AgentPort: Send {
    fn open_project(&mut self, root: PathBuf) -> PortCommandId;
    fn list_sessions(&mut self, project: ProjectId) -> PortCommandId;
    fn create_session(&mut self, project: ProjectId) -> PortCommandId;
    fn start_turn(&mut self, start: StartTurn) -> PortCommandId;
    fn interrupt_turn(&mut self, turn: TurnId) -> PortCommandId;
    fn rewind(&mut self, session: SessionId, checkpoint: u32) -> PortCommandId;
    fn engines(&mut self) -> PortCommandId;
    fn update_session(&mut self, session: SessionId, patch: SessionPatch) -> PortCommandId;
    fn delete_session(&mut self, session: SessionId) -> PortCommandId;
    /// Load the stored session-topic events once. The reply is `TranscriptLoaded`.
    fn load_transcript(&mut self, session: SessionId) -> PortCommandId;
    /// Read the last opened project root. The reply is `LastProjectLoaded`.
    fn load_last_project(&mut self) -> PortCommandId;
    /// Persist the opened project root. Fire-and-forget: no outcome comes back.
    fn save_last_project(&mut self, root: PathBuf);
    /// Read one project's serialized layout. The reply is `ProjectLayoutLoaded`.
    fn load_project_layout(&mut self, root: PathBuf) -> PortCommandId;
    /// Persist one project's serialized layout. Fire-and-forget.
    fn save_project_layout(&mut self, root: PathBuf, json: String);

    /// Drain at most one small frame's worth of results and streamed events.
    fn drain_events(&mut self, budget: Duration) -> Vec<PortEvent>;
}

fn drain_queue(queue: &mut VecDeque<PortEvent>, budget: Duration) -> Vec<PortEvent> {
    let deadline = Instant::now() + budget;
    let mut out = Vec::new();
    while out.len() < DRAIN_MAX_EVENTS && Instant::now() < deadline {
        let Some(event) = queue.pop_front() else {
            break;
        };
        out.push(event);
    }
    out
}

/// In-memory port for headless tests and screenshots. It completes commands by queueing
/// their outcomes, so tests exercise the same drain path as the real daemon link.
#[derive(Debug)]
pub struct FakePort {
    next_command: u64,
    next_turn: i64,
    queued: VecDeque<PortEvent>,
    project: Option<Project>,
    branch: Option<String>,
    sessions: Vec<SessionRow>,
    engines: Vec<EngineInfo>,
    layouts: std::collections::HashMap<PathBuf, String>,
}

impl Default for FakePort {
    fn default() -> Self {
        Self::new()
    }
}

impl FakePort {
    /// An empty fake with no project, sessions or engines.
    pub fn new() -> Self {
        Self {
            next_command: 0,
            next_turn: 0,
            queued: VecDeque::new(),
            project: None,
            branch: None,
            sessions: Vec::new(),
            engines: Vec::new(),
            layouts: std::collections::HashMap::new(),
        }
    }

    /// Seed the fake's successful command responses.
    pub fn with_state(
        mut self,
        project: Project,
        branch: Option<String>,
        sessions: Vec<SessionRow>,
        engines: Vec<EngineInfo>,
    ) -> Self {
        self.project = Some(project);
        self.branch = branch;
        self.sessions = sessions;
        self.engines = engines;
        self
    }

    /// Queue an event directly, for tests of replay and draining.
    pub fn push_event(&mut self, event: PortEvent) {
        self.queued.push_back(event);
    }

    /// Events still waiting after a budgeted drain.
    pub fn pending_events(&self) -> usize {
        self.queued.len()
    }

    fn issue(&mut self, operation: PortOperation, outcome: PortOutcome) -> PortCommandId {
        self.next_command += 1;
        let id = PortCommandId(self.next_command);
        self.queued.push_back(PortEvent::Command {
            id,
            operation,
            result: Ok(outcome),
        });
        id
    }
}

impl AgentPort for FakePort {
    fn open_project(&mut self, root: PathBuf) -> PortCommandId {
        let project = self.project.clone().unwrap_or_else(|| {
            let name = root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "project".to_owned());
            Project {
                id: ProjectId(1),
                root,
                name,
                created_at_ms: now_ms(),
            }
        });
        let branch = self.branch.clone();
        self.issue(
            PortOperation::OpenProject,
            PortOutcome::ProjectOpened { project, branch },
        )
    }

    fn list_sessions(&mut self, project: ProjectId) -> PortCommandId {
        let sessions = self
            .sessions
            .iter()
            .filter(|row| row.session.project == project)
            .cloned()
            .collect();
        self.issue(
            PortOperation::ListSessions,
            PortOutcome::SessionsListed { project, sessions },
        )
    }

    fn create_session(&mut self, project: ProjectId) -> PortCommandId {
        let id = SessionId(self.sessions.len() as i64 + 1);
        let now = now_ms();
        let row = SessionRow {
            session: Session {
                id,
                project,
                title: "New session".to_owned(),
                created_at_ms: now,
            },
            status: SessionStatus::Idle,
            last_active_ms: now,
            checkpoint: None,
            settings: SessionSettings::default(),
        };
        self.sessions.push(row.clone());
        self.issue(
            PortOperation::CreateSession,
            PortOutcome::SessionCreated { session: row },
        )
    }

    fn start_turn(&mut self, _start: StartTurn) -> PortCommandId {
        self.next_turn += 1;
        let turn = TurnId(self.next_turn);
        self.issue(PortOperation::StartTurn, PortOutcome::TurnStarted { turn })
    }

    fn load_last_project(&mut self) -> PortCommandId {
        self.issue(
            PortOperation::LoadLastProject,
            PortOutcome::LastProjectLoaded { root: None },
        )
    }

    fn save_last_project(&mut self, _root: PathBuf) {}

    fn load_project_layout(&mut self, root: PathBuf) -> PortCommandId {
        let json = self.layouts.get(&root).cloned();
        self.issue(
            PortOperation::LoadProjectLayout,
            PortOutcome::ProjectLayoutLoaded { root, json },
        )
    }

    fn save_project_layout(&mut self, root: PathBuf, json: String) {
        self.layouts.insert(root, json);
    }

    fn interrupt_turn(&mut self, turn: TurnId) -> PortCommandId {
        self.issue(
            PortOperation::InterruptTurn,
            PortOutcome::TurnInterrupted { turn },
        )
    }

    fn rewind(&mut self, session: SessionId, checkpoint: u32) -> PortCommandId {
        self.issue(
            PortOperation::Rewind,
            PortOutcome::Rewound {
                session,
                checkpoint,
            },
        )
    }

    fn engines(&mut self) -> PortCommandId {
        let engines = self.engines.clone();
        self.issue(PortOperation::Engines, PortOutcome::Engines { engines })
    }

    fn update_session(&mut self, session: SessionId, patch: SessionPatch) -> PortCommandId {
        let mut row = self
            .sessions
            .iter()
            .find(|row| row.session.id == session)
            .cloned()
            .unwrap_or_else(|| {
                let now = now_ms();
                SessionRow {
                    session: Session {
                        id: session,
                        project: ProjectId(1),
                        title: "session".to_owned(),
                        created_at_ms: now,
                    },
                    status: SessionStatus::Idle,
                    last_active_ms: now,
                    checkpoint: None,
                    settings: SessionSettings::default(),
                }
            });
        if let Some(title) = patch.title {
            row.session.title = title;
        }
        if let Some(settings) = patch.settings {
            row.settings = settings;
        }
        if let Some(existing) = self
            .sessions
            .iter_mut()
            .find(|existing| existing.session.id == session)
        {
            *existing = row.clone();
        }
        self.issue(
            PortOperation::UpdateSession,
            PortOutcome::SessionUpdated { session: row },
        )
    }

    fn delete_session(&mut self, session: SessionId) -> PortCommandId {
        self.sessions.retain(|row| row.session.id != session);
        self.issue(
            PortOperation::DeleteSession,
            PortOutcome::SessionDeleted { session },
        )
    }

    fn load_transcript(&mut self, session: SessionId) -> PortCommandId {
        self.issue(
            PortOperation::LoadTranscript,
            PortOutcome::TranscriptLoaded {
                session,
                events: Vec::new(),
            },
        )
    }

    fn drain_events(&mut self, budget: Duration) -> Vec<PortEvent> {
        drain_queue(&mut self.queued, budget)
    }
}
