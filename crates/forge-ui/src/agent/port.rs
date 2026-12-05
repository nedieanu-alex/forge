//! The UI-side agent bridge. Commands return at once; their results arrive through
//! [`AgentPort::drain_events`] so the UI thread never waits on IPC.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use forge_core::acp::{AcpAgentInfo, AgentId, AgentOrigin, AgentState, UserAgent};
use forge_core::agent::{
    SessionPatch, SessionRow, SessionSettings, SessionStatus, StartTurn, TurnId,
};
use forge_core::hydra::{HeadCall, HeadReply};
use forge_core::index::{IndexCall, IndexView};
use forge_core::ipc::EngineInfo;
use forge_core::ipc_index::IndexResponse;
use forge_core::ipc_repo::{
    BranchList, ChangeOutcome, FileDiff, RepoBlobRef, RepoError, RepoOutcome, RepoReply,
    RepoRequest, RepoStatus,
};
use forge_core::ipc_term::{TermId, TermInfo, TermSize, TermSpec};
use forge_core::{Event, Project, ProjectId, Session, SessionId, now_ms};

/// Most port events one frame may drain. The cap keeps a replay or a noisy turn from
/// monopolising the UI even when every individual event is cheap.
pub const DRAIN_MAX_EVENTS: usize = 256;

/// Correlates a command with its later outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PortCommandId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortOperation {
    OpenProject,
    ListProjects,
    ListSessions,
    CreateSession,
    StartTurn,
    InterruptTurn,
    Rewind,
    Engines,
    ReadAgentOptions,
    AddAgent,
    RemoveAgent,
    UpdateSession,
    DeleteSession,
    LoadTranscript,
    /// Read the last opened project root from the store kv (on the link thread).
    LoadLastProject,
    LoadProjectLayout,
    SaveProjectLayout,
    TermOpen,
    TermClose,
    TermList,
    TermInput,
    TermResize,
    TermSubscribe,
    TermSnapshot,
    Heads,
    Repo,
    Index,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortOutcome {
    ProjectOpened {
        project: Project,
        branch: Option<String>,
    },
    /// Known projects, most recently used first.
    ProjectsListed {
        projects: Vec<Project>,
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
        model_updates: bool,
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
    TerminalOpened {
        terminal: TermInfo,
    },
    TerminalClosed {
        terminal: TermId,
    },
    TerminalsListed {
        project: ProjectId,
        terminals: Vec<TermInfo>,
    },
    TerminalWritten {
        terminal: TermId,
    },
    TerminalResized {
        terminal: TermId,
    },
    /// An atomic terminal replay snapshot.
    TerminalSnapshot {
        terminal: TermId,
        next_seq: u64,
        data: Vec<u8>,
    },
    /// A terminal subscription opened with its atomic replay snapshot.
    TerminalSubscribed {
        terminal: TermId,
        next_seq: u64,
        data: Vec<u8>,
    },
    Heads {
        lead: SessionId,
        reply: HeadReply,
    },
    /// A source-control repository reply. `request` is echoed so one operation variant can
    /// correlate status, diff, mutation, branch and blob replies without fragile ordering.
    Repo {
        request: RepoRequest,
        reply: RepoReply,
    },
    /// A code-index reply. `call` is echoed so install, plan and status replies correlate
    /// without fragile ordering.
    Index {
        call: IndexCall,
        reply: IndexResponse,
    },
}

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
    Daemon(Event),
    /// Live terminal output; `seq` is the absolute sequence of the first byte.
    TerminalData {
        terminal: TermId,
        seq: u64,
        data: Vec<u8>,
    },
    /// The terminal output stream dropped or ended; subscribe again for a fresh snapshot.
    TerminalDropped {
        terminal: TermId,
    },
}

/// What the agentic UI needs from the daemon. Every method is fire-and-forget.
pub trait AgentPort: Send + 'static {
    fn open_project(&mut self, root: PathBuf) -> PortCommandId;
    /// Known projects for the project menu. The reply is `ProjectsListed`.
    fn list_projects(&mut self) -> PortCommandId;
    fn list_sessions(&mut self, project: ProjectId) -> PortCommandId;
    fn create_session(&mut self, project: ProjectId) -> PortCommandId;
    fn start_turn(&mut self, start: StartTurn) -> PortCommandId;
    fn interrupt_turn(&mut self, turn: TurnId) -> PortCommandId;
    fn rewind(&mut self, session: SessionId, checkpoint: u32) -> PortCommandId;
    fn engines(&mut self) -> PortCommandId;
    /// Turn the "Update model lists" switch on or off. The reply is `Engines` with the
    /// refreshed lists.
    fn set_model_updates(&mut self, on: bool) -> PortCommandId;
    fn read_agent_options(&mut self, agent: AgentId, project: Option<ProjectId>) -> PortCommandId;
    fn add_agent(&mut self, agent: UserAgent) -> PortCommandId;
    fn remove_agent(&mut self, agent: AgentId) -> PortCommandId;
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

    /// Open a terminal. The reply is `TerminalOpened`.
    fn term_open(&mut self, spec: TermSpec) -> PortCommandId;
    /// Close a terminal and kill its process tree. The reply is `TerminalClosed`.
    fn term_close(&mut self, terminal: TermId) -> PortCommandId;
    /// List one project's terminals. The reply is `TerminalsListed`.
    fn term_list(&mut self, project: ProjectId) -> PortCommandId;
    /// Write input bytes. The reply is `TerminalWritten`.
    fn term_input(&mut self, terminal: TermId, data: Vec<u8>) -> PortCommandId;
    /// Resize the PTY. The reply is `TerminalResized`.
    fn term_resize(&mut self, terminal: TermId, size: TermSize) -> PortCommandId;
    /// Subscribe to output. The reply is `TerminalSubscribed`; live frames are `TerminalData`.
    fn term_subscribe(&mut self, terminal: TermId) -> PortCommandId;
    /// Read an atomic replay snapshot. The reply is `TerminalSnapshot`.
    fn term_snapshot(&mut self, terminal: TermId) -> PortCommandId;

    /// Run one user-scoped Hydra head operation for `lead`. The reply is `Heads`.
    /// Create, wait and merge stay lead-only and are rejected by the daemon.
    fn head_call(&mut self, lead: SessionId, call: HeadCall) -> PortCommandId;

    /// Run one source-control repository request. The reply is `Repo`.
    fn repo(&mut self, request: RepoRequest) -> PortCommandId;

    /// Run one user-scoped code-index operation. The reply is `Index`.
    /// `Explore` stays capability-scoped for agents and is not part of the UI surface.
    fn index_call(&mut self, call: IndexCall) -> PortCommandId;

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FakeAgentCall {
    Read {
        agent: AgentId,
        project: Option<ProjectId>,
    },
    Add(UserAgent),
    Remove(AgentId),
}

#[derive(Clone, Debug, Default)]
pub struct FakeLog(Arc<Mutex<FakeLogInner>>);

#[derive(Debug, Default)]
struct FakeLogInner {
    turns: Vec<StartTurn>,
    agent_calls: Vec<FakeAgentCall>,
}

impl FakeLog {
    fn with<T>(&self, f: impl FnOnce(&mut FakeLogInner) -> T) -> T {
        let mut inner = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut inner)
    }

    pub fn started_turns(&self) -> Vec<StartTurn> {
        self.with(|inner| inner.turns.clone())
    }

    pub fn agent_calls(&self) -> Vec<FakeAgentCall> {
        self.with(|inner| inner.agent_calls.clone())
    }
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
    model_updates: bool,
    layouts: std::collections::HashMap<PathBuf, String>,
    next_terminal: u64,
    term_opens: Vec<TermSpec>,
    term_inputs: Vec<(TermId, Vec<u8>)>,
    term_resizes: Vec<(TermId, TermSize)>,
    term_closes: Vec<TermId>,
    term_subscriptions: Vec<TermId>,
    head_calls: Vec<(SessionId, HeadCall)>,
    head_views: std::collections::HashMap<SessionId, forge_core::hydra::HeadsView>,
    head_diffs: std::collections::HashMap<forge_core::hydra::HeadId, forge_core::hydra::HeadDiff>,
    repo_requests: Vec<RepoRequest>,
    repo_replies: VecDeque<Result<RepoOutcome, RepoError>>,
    blob_replies: Vec<(RepoBlobRef, String, Vec<u8>)>,
    index_calls: Vec<IndexCall>,
    index_view: IndexView,
    log: FakeLog,
    agent_read_failure: Option<String>,
}

impl Default for FakePort {
    fn default() -> Self {
        Self::new()
    }
}

impl FakePort {
    /// This fake with these engines; `engines` and `set_model_updates` answer with them.
    pub fn with_engines(mut self, engines: Vec<EngineInfo>) -> Self {
        self.engines = engines;
        self
    }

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
            model_updates: true,
            layouts: std::collections::HashMap::new(),
            next_terminal: 0,
            term_opens: Vec::new(),
            term_inputs: Vec::new(),
            term_resizes: Vec::new(),
            term_closes: Vec::new(),
            term_subscriptions: Vec::new(),
            head_calls: Vec::new(),
            head_views: std::collections::HashMap::new(),
            head_diffs: std::collections::HashMap::new(),
            repo_requests: Vec::new(),
            repo_replies: VecDeque::new(),
            blob_replies: Vec::new(),
            index_calls: Vec::new(),
            index_view: IndexView {
                backend: forge_core::index::IndexKind::None,
                version: None,
                auto: true,
                projects: Vec::new(),
            },
            log: FakeLog::default(),
            agent_read_failure: None,
        }
    }

    pub fn log(&self) -> FakeLog {
        self.log.clone()
    }

    pub fn with_agent_read_failure(mut self, message: &str) -> Self {
        self.agent_read_failure = Some(message.to_owned());
        self
    }

    fn engines_reply(&mut self, operation: PortOperation) -> PortCommandId {
        let engines = self.engines.clone();
        let model_updates = self.model_updates;
        self.issue(
            operation,
            PortOutcome::Engines {
                engines,
                model_updates,
            },
        )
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

    pub fn term_opens(&self) -> &[TermSpec] {
        &self.term_opens
    }

    pub fn term_inputs(&self) -> &[(TermId, Vec<u8>)] {
        &self.term_inputs
    }

    pub fn term_resizes(&self) -> &[(TermId, TermSize)] {
        &self.term_resizes
    }

    pub fn term_closes(&self) -> &[TermId] {
        &self.term_closes
    }

    pub fn term_subscriptions(&self) -> &[TermId] {
        &self.term_subscriptions
    }

    /// Seed the heads snapshot one lead returns for `List`.
    pub fn with_heads(mut self, lead: SessionId, view: forge_core::hydra::HeadsView) -> Self {
        self.head_views.insert(lead, view);
        self
    }

    pub fn with_head_diff(mut self, diff: forge_core::hydra::HeadDiff) -> Self {
        self.head_diffs.insert(diff.head, diff);
        self
    }

    pub fn head_calls(&self) -> &[(SessionId, HeadCall)] {
        &self.head_calls
    }

    pub fn repo_requests(&self) -> &[RepoRequest] {
        &self.repo_requests
    }

    /// Queue the next repo domain reply. Without one the fake answers an empty successful
    /// value of the matching shape, so screenshot and shell wiring tests stay simple.
    pub fn push_repo_reply(&mut self, result: Result<RepoOutcome, RepoError>) {
        self.repo_replies.push_back(result);
    }

    /// Answer one blob request with bytes, regardless of where other repo replies are queued.
    pub fn push_blob_reply(&mut self, reference: RepoBlobRef, path: &str, data: &[u8]) {
        self.blob_replies
            .push((reference, path.to_owned(), data.to_vec()));
    }

    /// Seed the daemon-wide index view `Status` returns.
    pub fn with_index_view(mut self, view: IndexView) -> Self {
        self.index_view = view;
        self
    }

    pub fn index_calls(&self) -> &[IndexCall] {
        &self.index_calls
    }

    fn issue(&mut self, operation: PortOperation, outcome: PortOutcome) -> PortCommandId {
        self.issue_result(operation, Ok(outcome))
    }

    fn issue_result(
        &mut self,
        operation: PortOperation,
        result: Result<PortOutcome, String>,
    ) -> PortCommandId {
        self.next_command += 1;
        let id = PortCommandId(self.next_command);
        self.queued.push_back(PortEvent::Command {
            id,
            operation,
            result,
        });
        id
    }
}

fn default_repo_outcome(request: &RepoRequest) -> RepoOutcome {
    match request {
        RepoRequest::Blob {
            reference, path, ..
        } => RepoOutcome::Blob {
            reference: *reference,
            path: path.clone(),
            data: Vec::new(),
        },
        RepoRequest::Status { .. } => RepoOutcome::Status(RepoStatus {
            branch: Some("main".to_owned()),
            head: Some("0000000000000000000000000000000000000000".to_owned()),
            ahead: 0,
            behind: 0,
            entries: Vec::new(),
        }),
        RepoRequest::Diff { path, side, .. } => RepoOutcome::Diff(FileDiff {
            path: path.clone(),
            side: *side,
            hunks: Vec::new(),
            binary: false,
        }),
        RepoRequest::Stage { .. } => RepoOutcome::Changed(ChangeOutcome {
            changed: true,
            safety_ref: None,
        }),
        RepoRequest::Commit { .. } => RepoOutcome::Committed {
            oid: "0000000000000000000000000000000000000000".to_owned(),
        },
        RepoRequest::Branches { .. } => RepoOutcome::Branches(BranchList {
            current: Some("main".to_owned()),
            branches: vec!["main".to_owned()],
        }),
        RepoRequest::CreateBranch { .. } => RepoOutcome::BranchCreated,
        RepoRequest::SwitchBranch { .. } => RepoOutcome::BranchSwitched,
    }
}

impl AgentPort for FakePort {
    fn list_projects(&mut self) -> PortCommandId {
        let projects = self.project.iter().cloned().collect();
        self.issue(
            PortOperation::ListProjects,
            PortOutcome::ProjectsListed { projects },
        )
    }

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

    fn start_turn(&mut self, start: StartTurn) -> PortCommandId {
        self.log.with(|inner| inner.turns.push(start));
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
        let model_updates = self.model_updates;
        self.issue(
            PortOperation::Engines,
            PortOutcome::Engines {
                engines,
                model_updates,
            },
        )
    }

    fn set_model_updates(&mut self, on: bool) -> PortCommandId {
        self.model_updates = on;
        self.engines()
    }

    fn read_agent_options(&mut self, agent: AgentId, project: Option<ProjectId>) -> PortCommandId {
        self.log.with(|inner| {
            inner.agent_calls.push(FakeAgentCall::Read {
                agent: agent.clone(),
                project,
            })
        });
        let state = match &self.agent_read_failure {
            Some(message) => AgentState::Failed {
                message: message.clone(),
            },
            None => AgentState::Ready,
        };
        for info in &mut self.engines {
            if let Some(acp) = info.acp.as_mut().filter(|acp| acp.agent == agent) {
                if state == AgentState::Ready {
                    acp.options_read_at_ms = Some(now_ms());
                }
                acp.state = state.clone();
            }
        }
        self.engines_reply(PortOperation::ReadAgentOptions)
    }

    fn add_agent(&mut self, agent: UserAgent) -> PortCommandId {
        self.log
            .with(|inner| inner.agent_calls.push(FakeAgentCall::Add(agent.clone())));
        let slug: String = agent
            .name
            .to_lowercase()
            .chars()
            .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
            .collect();
        let Ok(id) = AgentId::try_from(format!("user-{}", slug.trim_matches('-'))) else {
            return self.issue_result(
                PortOperation::AddAgent,
                Err(format!("{} is not a usable agent name", agent.name)),
            );
        };
        self.engines.push(EngineInfo {
            kind: forge_core::engine::EngineKind::Acp,
            command: agent.command.clone(),
            installed: true,
            version: None,
            capabilities: forge_core::engine::Capabilities {
                streaming_text: true,
                thinking: true,
                tool_calls: true,
                usage: true,
                exact_cost: false,
                resume: true,
                plan_usage: false,
                effort: true,
            },
            model_choices: Vec::new(),
            models: Vec::new(),
            models_source: None,
            acp: Some(AcpAgentInfo {
                agent: id,
                name: agent.name,
                origin: AgentOrigin::User,
                state: AgentState::Unread,
                options: Vec::new(),
                options_read_at_ms: None,
                website: None,
            }),
        });
        self.engines_reply(PortOperation::AddAgent)
    }

    fn remove_agent(&mut self, agent: AgentId) -> PortCommandId {
        self.log
            .with(|inner| inner.agent_calls.push(FakeAgentCall::Remove(agent.clone())));
        self.engines
            .retain(|info| info.acp.as_ref().is_none_or(|acp| acp.agent != agent));
        self.engines_reply(PortOperation::RemoveAgent)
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

    fn term_open(&mut self, spec: TermSpec) -> PortCommandId {
        self.next_terminal += 1;
        let terminal = TermInfo {
            id: TermId(self.next_terminal),
            project: spec.project,
            kind: spec.kind,
            cwd: spec.cwd.clone(),
            shell: PathBuf::from(if cfg!(windows) {
                "powershell.exe"
            } else {
                "bash"
            }),
            size: spec.size,
            running: false,
            exit: None,
            opened_by: None,
        };
        self.term_opens.push(spec);
        self.issue(
            PortOperation::TermOpen,
            PortOutcome::TerminalOpened { terminal },
        )
    }

    fn term_close(&mut self, terminal: TermId) -> PortCommandId {
        self.term_closes.push(terminal);
        self.issue(
            PortOperation::TermClose,
            PortOutcome::TerminalClosed { terminal },
        )
    }

    fn term_list(&mut self, project: ProjectId) -> PortCommandId {
        self.issue(
            PortOperation::TermList,
            PortOutcome::TerminalsListed {
                project,
                terminals: Vec::new(),
            },
        )
    }

    fn term_input(&mut self, terminal: TermId, data: Vec<u8>) -> PortCommandId {
        self.term_inputs.push((terminal, data));
        self.issue(
            PortOperation::TermInput,
            PortOutcome::TerminalWritten { terminal },
        )
    }

    fn term_resize(&mut self, terminal: TermId, size: TermSize) -> PortCommandId {
        self.term_resizes.push((terminal, size));
        self.issue(
            PortOperation::TermResize,
            PortOutcome::TerminalResized { terminal },
        )
    }

    fn term_subscribe(&mut self, terminal: TermId) -> PortCommandId {
        self.term_subscriptions.push(terminal);
        self.issue(
            PortOperation::TermSubscribe,
            PortOutcome::TerminalSubscribed {
                terminal,
                next_seq: 0,
                data: Vec::new(),
            },
        )
    }

    fn term_snapshot(&mut self, terminal: TermId) -> PortCommandId {
        self.issue(
            PortOperation::TermSnapshot,
            PortOutcome::TerminalSnapshot {
                terminal,
                next_seq: 0,
                data: Vec::new(),
            },
        )
    }

    fn head_call(&mut self, lead: SessionId, call: HeadCall) -> PortCommandId {
        self.head_calls.push((lead, call.clone()));
        let reply = match call {
            HeadCall::List => {
                let view = self.head_views.get(&lead).cloned().unwrap_or_else(|| {
                    let pair = self
                        .sessions
                        .iter()
                        .find(|row| row.session.id == lead)
                        .and_then(|row| row.settings.pair.as_ref())
                        .and_then(forge_core::hydra::builtin_recipe)
                        .map(|pair| pair.view());
                    forge_core::hydra::HeadsView {
                        pair,
                        heads: Vec::new(),
                    }
                });
                Ok(HeadReply::Listed(view))
            }
            HeadCall::Diff { head } => self
                .head_diffs
                .get(&head)
                .cloned()
                .map(HeadReply::Diff)
                .ok_or_else(|| "no such head diff".to_owned()),
            HeadCall::Open { .. } => Ok(HeadReply::Opened),
            HeadCall::Close { .. } => Ok(HeadReply::Closed),
            HeadCall::Interrupt { head } | HeadCall::Send { head, .. } => {
                let row = self
                    .head_views
                    .get(&lead)
                    .and_then(|view| view.heads.iter().find(|row| row.id == head))
                    .cloned();
                match row {
                    Some(row) if matches!(call, HeadCall::Interrupt { .. }) => {
                        Ok(HeadReply::Interrupted(row))
                    }
                    Some(row) => Ok(HeadReply::Sent(row)),
                    None => Err("no such head".to_owned()),
                }
            }
            HeadCall::Create(_) | HeadCall::Wait(_) | HeadCall::Merge { .. } => {
                Err("user may not use lead-only head operations".to_owned())
            }
        };
        self.issue_result(
            PortOperation::Heads,
            reply.map(|reply| PortOutcome::Heads { lead, reply }),
        )
    }

    fn repo(&mut self, request: RepoRequest) -> PortCommandId {
        let blob_result = match &request {
            RepoRequest::Blob {
                reference, path, ..
            } => self
                .blob_replies
                .iter()
                .position(|(r, p, _)| r == reference && p == path)
                .map(|index| self.blob_replies.remove(index))
                .map(|(reference, path, data)| {
                    Ok(RepoOutcome::Blob {
                        reference,
                        path,
                        data,
                    })
                }),
            _ => None,
        };
        let result = blob_result.unwrap_or_else(|| {
            self.repo_replies
                .pop_front()
                .unwrap_or_else(|| Ok(default_repo_outcome(&request)))
        });
        self.repo_requests.push(request.clone());
        self.issue(
            PortOperation::Repo,
            PortOutcome::Repo {
                request,
                reply: RepoReply { result },
            },
        )
    }

    fn index_call(&mut self, call: IndexCall) -> PortCommandId {
        use forge_core::index::{IndexKind, IndexReply};
        self.index_calls.push(call.clone());
        let reply = match &call {
            IndexCall::Status => Ok(IndexReply::View {
                view: self.index_view.clone(),
            }),
            IndexCall::InstallPlan { dest } => Ok(IndexReply::Plan {
                plan: forge_core::index::InstallPlan {
                    version: "1.6.7".to_owned(),
                    url: "https://github.com/colbymchenry/codegraph/releases/download/v1.6.7"
                        .to_owned(),
                    size: 56_032_608,
                    dest: dest.clone(),
                    sha256: "0".repeat(64),
                },
            }),
            IndexCall::Install { .. } => {
                self.index_view.backend = IndexKind::CodeGraph;
                self.index_view.version = Some("1.6.7".to_owned());
                Ok(IndexReply::Installed {
                    view: self.index_view.clone(),
                })
            }
            IndexCall::Refresh { .. } => Ok(IndexReply::Ok),
            IndexCall::SetAuto { auto } => {
                self.index_view.auto = *auto;
                Ok(IndexReply::Ok)
            }
            IndexCall::Explore { query } => Ok(IndexReply::Explored {
                explored: forge_core::index::Explored::new(
                    format!("fake index answer for {}", query.as_str()),
                    false,
                ),
            }),
        };
        self.issue(
            PortOperation::Index,
            PortOutcome::Index {
                call,
                reply: IndexResponse { result: reply },
            },
        )
    }

    fn drain_events(&mut self, budget: Duration) -> Vec<PortEvent> {
        drain_queue(&mut self.queued, budget)
    }
}
