//! `AgentPort` over the daemon IPC client. The UI sends commands into a channel; a worker
//! task waits on the daemon, so the UI thread never blocks on IPC.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use forge_core::acp::{AgentId, UserAgent};
use forge_core::agent::{SessionPatch, StartTurn, TurnId};
use forge_core::hydra::HeadCall;
use forge_core::index::IndexCall;
use forge_core::ipc_repo::RepoRequest;
use forge_core::ipc_term::{TermId, TermSize, TermSpec};
use forge_core::{Event, ProjectId, SessionId, Topic};
use forge_daemon::client::{Client, TermStream};
use forge_paths::DataDir;
use forge_ui::agent::{
    AgentPort, DRAIN_MAX_EVENTS, PortCommandId, PortConnection, PortEvent, PortOperation,
    PortOutcome,
};
use tokio::sync::mpsc;

const CONNECT_RETRY: Duration = Duration::from_millis(250);

#[derive(Debug)]
enum AgentListCall {
    Read {
        agent: AgentId,
        project: Option<ProjectId>,
    },
    Add(UserAgent),
    Remove(AgentId),
}

enum LinkCommand {
    Stop,
    ListProjects {
        id: PortCommandId,
    },
    OpenProject {
        id: PortCommandId,
        root: PathBuf,
    },
    ListSessions {
        id: PortCommandId,
        project: ProjectId,
    },
    CreateSession {
        id: PortCommandId,
        project: ProjectId,
    },
    StartTurn {
        id: PortCommandId,
        start: StartTurn,
    },
    InterruptTurn {
        id: PortCommandId,
        turn: TurnId,
    },
    Rewind {
        id: PortCommandId,
        session: SessionId,
        checkpoint: u32,
    },
    Engines {
        id: PortCommandId,
        /// Set the "Update model lists" switch first.
        set_updates: Option<bool>,
    },
    AgentList {
        id: PortCommandId,
        call: AgentListCall,
    },
    UpdateSession {
        id: PortCommandId,
        session: SessionId,
        patch: SessionPatch,
    },
    DeleteSession {
        id: PortCommandId,
        session: SessionId,
    },
    LoadTranscript {
        id: PortCommandId,
        session: SessionId,
    },
    LoadLastProject {
        id: PortCommandId,
    },
    SaveLastProject {
        root: PathBuf,
    },
    LoadProjectLayout {
        id: PortCommandId,
        root: PathBuf,
    },
    SaveProjectLayout {
        root: PathBuf,
        json: String,
    },
    TermOpen {
        id: PortCommandId,
        spec: TermSpec,
    },
    TermClose {
        id: PortCommandId,
        terminal: TermId,
    },
    TermList {
        id: PortCommandId,
        project: ProjectId,
    },
    TermInput {
        id: PortCommandId,
        terminal: TermId,
        data: Vec<u8>,
    },
    TermResize {
        id: PortCommandId,
        terminal: TermId,
        size: TermSize,
    },
    TermSubscribe {
        id: PortCommandId,
        terminal: TermId,
    },
    TermSnapshot {
        id: PortCommandId,
        terminal: TermId,
    },
    Heads {
        id: PortCommandId,
        lead: SessionId,
        call: HeadCall,
    },
    Index {
        id: PortCommandId,
        call: IndexCall,
    },
    Repo {
        id: PortCommandId,
        request: RepoRequest,
    },
}

impl LinkCommand {
    fn operation(&self) -> PortOperation {
        match self {
            LinkCommand::Stop => PortOperation::OpenProject,
            LinkCommand::OpenProject { .. } => PortOperation::OpenProject,
            LinkCommand::ListProjects { .. } => PortOperation::ListProjects,
            LinkCommand::ListSessions { .. } => PortOperation::ListSessions,
            LinkCommand::CreateSession { .. } => PortOperation::CreateSession,
            LinkCommand::StartTurn { .. } => PortOperation::StartTurn,
            LinkCommand::InterruptTurn { .. } => PortOperation::InterruptTurn,
            LinkCommand::Rewind { .. } => PortOperation::Rewind,
            LinkCommand::Engines { .. } => PortOperation::Engines,
            LinkCommand::AgentList { call, .. } => match call {
                AgentListCall::Read { .. } => PortOperation::ReadAgentOptions,
                AgentListCall::Add(_) => PortOperation::AddAgent,
                AgentListCall::Remove(_) => PortOperation::RemoveAgent,
            },
            LinkCommand::UpdateSession { .. } => PortOperation::UpdateSession,
            LinkCommand::DeleteSession { .. } => PortOperation::DeleteSession,
            LinkCommand::LoadTranscript { .. } => PortOperation::LoadTranscript,
            LinkCommand::LoadLastProject { .. } => PortOperation::LoadLastProject,
            LinkCommand::SaveLastProject { .. } => PortOperation::LoadLastProject,
            LinkCommand::LoadProjectLayout { .. } => PortOperation::LoadProjectLayout,
            LinkCommand::SaveProjectLayout { .. } => PortOperation::SaveProjectLayout,
            LinkCommand::TermOpen { .. } => PortOperation::TermOpen,
            LinkCommand::TermClose { .. } => PortOperation::TermClose,
            LinkCommand::TermList { .. } => PortOperation::TermList,
            LinkCommand::TermInput { .. } => PortOperation::TermInput,
            LinkCommand::TermResize { .. } => PortOperation::TermResize,
            LinkCommand::TermSubscribe { .. } => PortOperation::TermSubscribe,
            LinkCommand::TermSnapshot { .. } => PortOperation::TermSnapshot,
            LinkCommand::Heads { .. } => PortOperation::Heads,
            LinkCommand::Repo { .. } => PortOperation::Repo,
            LinkCommand::Index { .. } => PortOperation::Index,
        }
    }

    fn id(&self) -> PortCommandId {
        match self {
            LinkCommand::Stop => PortCommandId(0),
            LinkCommand::OpenProject { id, .. }
            | LinkCommand::ListProjects { id }
            | LinkCommand::ListSessions { id, .. }
            | LinkCommand::CreateSession { id, .. }
            | LinkCommand::StartTurn { id, .. }
            | LinkCommand::InterruptTurn { id, .. }
            | LinkCommand::Rewind { id, .. }
            | LinkCommand::UpdateSession { id, .. }
            | LinkCommand::DeleteSession { id, .. }
            | LinkCommand::LoadTranscript { id, .. }
            | LinkCommand::LoadLastProject { id }
            | LinkCommand::LoadProjectLayout { id, .. }
            | LinkCommand::TermOpen { id, .. }
            | LinkCommand::TermClose { id, .. }
            | LinkCommand::TermList { id, .. }
            | LinkCommand::TermInput { id, .. }
            | LinkCommand::TermResize { id, .. }
            | LinkCommand::TermSubscribe { id, .. }
            | LinkCommand::TermSnapshot { id, .. }
            | LinkCommand::Heads { id, .. }
            | LinkCommand::Repo { id, .. }
            | LinkCommand::Index { id, .. }
            | LinkCommand::AgentList { id, .. }
            | LinkCommand::Engines { id, .. } => *id,
            LinkCommand::SaveLastProject { .. } | LinkCommand::SaveProjectLayout { .. } => {
                PortCommandId(0)
            }
        }
    }
}

struct Outbox {
    events: Mutex<VecDeque<PortEvent>>,
    repaint: Mutex<Option<egui::Context>>,
}

type EventQueue = Arc<Outbox>;

fn push(queue: &EventQueue, event: PortEvent) {
    if let Ok(mut guard) = queue.events.lock() {
        guard.push_back(event);
    }
    // Engine deltas are already coalesced by the daemon at 100 ms, so one request per arrival
    // stays below the 30 Hz repaint ceiling while keeping idle frames at zero.
    if let Ok(ctx) = queue.repaint.lock()
        && let Some(ctx) = ctx.as_ref()
    {
        ctx.request_repaint();
    }
}

fn outcome(
    queue: &EventQueue,
    id: PortCommandId,
    operation: PortOperation,
    result: Result<PortOutcome, String>,
) {
    push(
        queue,
        PortEvent::Command {
            id,
            operation,
            result: result.map_err(|error| one_line(&error)),
        },
    );
}

const SHOWN_ERROR_CHARS: usize = 160;

/// The UI shows one short line; the full text is already in the log.
fn one_line(error: &str) -> String {
    let first = error.lines().next().unwrap_or_default().trim_end();
    if first.chars().count() <= SHOWN_ERROR_CHARS && first.len() == error.trim_end().len() {
        return first.to_owned();
    }
    let mut short: String = first
        .chars()
        .take(SHOWN_ERROR_CHARS)
        .collect::<String>()
        .trim_end()
        .to_owned();
    short.push('…');
    short
}

const LAST_PROJECT_KEY: &str = "ui.last_project_root";

fn read_last_project(data: &DataDir) -> Option<PathBuf> {
    use forge_store::Store as _;
    let store = forge_store::SqliteStore::open(&data.db_path())
        .map_err(|err| tracing::warn!("cannot open the store for ui kv: {err}"))
        .ok()?;
    store
        .kv_get(LAST_PROJECT_KEY)
        .ok()
        .flatten()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn write_last_project(data: &DataDir, root: &std::path::Path) {
    use forge_store::Store as _;
    if let Ok(store) = forge_store::SqliteStore::open(&data.db_path())
        && let Err(err) = store.kv_set(LAST_PROJECT_KEY, &root.to_string_lossy())
    {
        tracing::warn!("cannot save the last project root: {err}");
    }
}

const TRANSCRIPT_PAGE: usize = 1000;

/// Read one session's stored events on the link thread. The daemon publishes only after
/// appending, so this snapshot plus the live stream has no hole.
fn read_transcript(data: &DataDir, session: SessionId) -> Result<Vec<Event>, String> {
    use forge_store::Store as _;
    let store = forge_store::SqliteStore::open(&data.db_path())
        .map_err(|err| format!("cannot open the store for the transcript: {err}"))?;
    let topic = Topic::session(session);
    let mut after = None;
    let mut events = Vec::new();
    loop {
        let batch = store
            .events_after(after, Some(&topic), TRANSCRIPT_PAGE)
            .map_err(|err| format!("cannot read the transcript: {err}"))?;
        let len = batch.len();
        after = batch.last().map(|event| event.seq);
        events.extend(batch);
        if len < TRANSCRIPT_PAGE {
            break;
        }
    }
    Ok(events)
}

fn layout_key(root: &std::path::Path) -> String {
    format!("ui.project_layout.{}", root.to_string_lossy())
}

fn read_project_layout(data: &DataDir, root: &std::path::Path) -> Option<String> {
    use forge_store::Store as _;
    let store = forge_store::SqliteStore::open(&data.db_path())
        .map_err(|err| tracing::warn!("cannot open the store for ui layout kv: {err}"))
        .ok()?;
    store
        .kv_get(&layout_key(root))
        .ok()
        .flatten()
        .filter(|value| !value.is_empty())
}

fn write_project_layout(data: &DataDir, root: &std::path::Path, json: &str) {
    use forge_store::Store as _;
    if let Ok(store) = forge_store::SqliteStore::open(&data.db_path())
        && let Err(err) = store.kv_set(&layout_key(root), json)
    {
        tracing::warn!("cannot save the project layout: {err}");
    }
}

/// Store-kv commands the worker answers locally. These never reach the daemon, and they
/// run on the link thread so SQLite never blocks or races the UI thread.
fn kv_command(data: &DataDir, command: &LinkCommand) -> Option<(PortCommandId, PortOutcome)> {
    match command {
        LinkCommand::LoadLastProject { id } => Some((
            *id,
            PortOutcome::LastProjectLoaded {
                root: read_last_project(data),
            },
        )),
        LinkCommand::SaveLastProject { root } => {
            write_last_project(data, root);
            None
        }
        LinkCommand::LoadProjectLayout { id, root } => Some((
            *id,
            PortOutcome::ProjectLayoutLoaded {
                root: root.clone(),
                json: read_project_layout(data, root),
            },
        )),
        LinkCommand::SaveProjectLayout { root, json } => {
            write_project_layout(data, root, json);
            None
        }
        _ => None,
    }
}

/// The daemon-backed port. Dropping it stops its worker thread.
pub struct AgentLink {
    tx: mpsc::UnboundedSender<LinkCommand>,
    queue: EventQueue,
    next_command: AtomicU64,
    thread: Option<JoinHandle<()>>,
}

impl AgentLink {
    /// Connect to the daemon of `data` in the background. The constructor returns immediately.
    pub fn connect(data: &DataDir) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let queue: EventQueue = Arc::new(Outbox {
            events: Mutex::new(VecDeque::new()),
            repaint: Mutex::new(None),
        });
        let thread_queue = Arc::clone(&queue);
        let data = data.clone();
        let thread = std::thread::Builder::new()
            .name("agent-link".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .worker_threads(2)
                    .build();
                let Ok(runtime) = runtime else {
                    push(
                        &thread_queue,
                        PortEvent::Connection(PortConnection::Failed {
                            message: "cannot start the agent-link runtime".to_owned(),
                        }),
                    );
                    return;
                };
                runtime.block_on(worker(data, rx, thread_queue));
            });
        let thread = match thread {
            Ok(thread) => Some(thread),
            Err(err) => {
                push(
                    &queue,
                    PortEvent::Connection(PortConnection::Failed {
                        message: format!("cannot start the agent-link thread: {err}"),
                    }),
                );
                None
            }
        };
        Self {
            tx,
            queue,
            next_command: AtomicU64::new(0),
            thread,
        }
    }

    /// Give the worker the egui context once the window exists. Events arriving before this are
    /// still queued; afterwards every arrival wakes the UI without polling.
    pub fn set_repaint_context(&self, ctx: egui::Context) {
        if let Ok(mut repaint) = self.queue.repaint.lock() {
            *repaint = Some(ctx);
        }
    }

    fn issue(&self, command: impl FnOnce(PortCommandId) -> LinkCommand) -> PortCommandId {
        let id = PortCommandId(self.next_command.fetch_add(1, Ordering::SeqCst) + 1);
        let command = command(id);
        let operation = command.operation();
        if self.tx.send(command).is_err() {
            outcome(
                &self.queue,
                id,
                operation,
                Err("the daemon link is stopped".to_owned()),
            );
        }
        id
    }
}

impl Drop for AgentLink {
    fn drop(&mut self) {
        let _ = self.tx.send(LinkCommand::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl AgentPort for AgentLink {
    fn open_project(&mut self, root: PathBuf) -> PortCommandId {
        self.issue(|id| LinkCommand::OpenProject { id, root })
    }

    fn list_projects(&mut self) -> PortCommandId {
        self.issue(|id| LinkCommand::ListProjects { id })
    }

    fn list_sessions(&mut self, project: ProjectId) -> PortCommandId {
        self.issue(|id| LinkCommand::ListSessions { id, project })
    }

    fn create_session(&mut self, project: ProjectId) -> PortCommandId {
        self.issue(|id| LinkCommand::CreateSession { id, project })
    }

    fn start_turn(&mut self, start: StartTurn) -> PortCommandId {
        self.issue(|id| LinkCommand::StartTurn { id, start })
    }

    fn interrupt_turn(&mut self, turn: TurnId) -> PortCommandId {
        self.issue(|id| LinkCommand::InterruptTurn { id, turn })
    }

    fn rewind(&mut self, session: SessionId, checkpoint: u32) -> PortCommandId {
        self.issue(|id| LinkCommand::Rewind {
            id,
            session,
            checkpoint,
        })
    }

    fn engines(&mut self) -> PortCommandId {
        self.issue(|id| LinkCommand::Engines {
            id,
            set_updates: None,
        })
    }

    fn set_model_updates(&mut self, on: bool) -> PortCommandId {
        self.issue(|id| LinkCommand::Engines {
            id,
            set_updates: Some(on),
        })
    }

    fn read_agent_options(&mut self, agent: AgentId, project: Option<ProjectId>) -> PortCommandId {
        self.issue(|id| LinkCommand::AgentList {
            id,
            call: AgentListCall::Read { agent, project },
        })
    }

    fn add_agent(&mut self, agent: UserAgent) -> PortCommandId {
        self.issue(|id| LinkCommand::AgentList {
            id,
            call: AgentListCall::Add(agent),
        })
    }

    fn remove_agent(&mut self, agent: AgentId) -> PortCommandId {
        self.issue(|id| LinkCommand::AgentList {
            id,
            call: AgentListCall::Remove(agent),
        })
    }

    fn update_session(&mut self, session: SessionId, patch: SessionPatch) -> PortCommandId {
        self.issue(|id| LinkCommand::UpdateSession { id, session, patch })
    }

    fn delete_session(&mut self, session: SessionId) -> PortCommandId {
        self.issue(|id| LinkCommand::DeleteSession { id, session })
    }

    fn load_transcript(&mut self, session: SessionId) -> PortCommandId {
        self.issue(|id| LinkCommand::LoadTranscript { id, session })
    }

    fn load_last_project(&mut self) -> PortCommandId {
        self.issue(|id| LinkCommand::LoadLastProject { id })
    }

    fn save_last_project(&mut self, root: PathBuf) {
        let _ = self.tx.send(LinkCommand::SaveLastProject { root });
    }

    fn load_project_layout(&mut self, root: PathBuf) -> PortCommandId {
        self.issue(|id| LinkCommand::LoadProjectLayout { id, root })
    }

    fn save_project_layout(&mut self, root: PathBuf, json: String) {
        let _ = self.tx.send(LinkCommand::SaveProjectLayout { root, json });
    }

    fn term_open(&mut self, spec: TermSpec) -> PortCommandId {
        self.issue(|id| LinkCommand::TermOpen { id, spec })
    }

    fn term_close(&mut self, terminal: TermId) -> PortCommandId {
        self.issue(|id| LinkCommand::TermClose { id, terminal })
    }

    fn term_list(&mut self, project: ProjectId) -> PortCommandId {
        self.issue(|id| LinkCommand::TermList { id, project })
    }

    fn term_input(&mut self, terminal: TermId, data: Vec<u8>) -> PortCommandId {
        self.issue(|id| LinkCommand::TermInput { id, terminal, data })
    }

    fn term_resize(&mut self, terminal: TermId, size: TermSize) -> PortCommandId {
        self.issue(|id| LinkCommand::TermResize { id, terminal, size })
    }

    fn term_subscribe(&mut self, terminal: TermId) -> PortCommandId {
        self.issue(|id| LinkCommand::TermSubscribe { id, terminal })
    }

    fn term_snapshot(&mut self, terminal: TermId) -> PortCommandId {
        self.issue(|id| LinkCommand::TermSnapshot { id, terminal })
    }

    fn head_call(&mut self, lead: SessionId, call: HeadCall) -> PortCommandId {
        self.issue(|id| LinkCommand::Heads { id, lead, call })
    }

    fn repo(&mut self, request: RepoRequest) -> PortCommandId {
        self.issue(|id| LinkCommand::Repo { id, request })
    }

    fn index_call(&mut self, call: IndexCall) -> PortCommandId {
        self.issue(|id| LinkCommand::Index { id, call })
    }

    fn drain_events(&mut self, budget: Duration) -> Vec<PortEvent> {
        let deadline = Instant::now() + budget;
        let mut out = Vec::new();
        while out.len() < DRAIN_MAX_EVENTS && Instant::now() < deadline {
            let event = self
                .queue
                .events
                .lock()
                .ok()
                .and_then(|mut q| q.pop_front());
            let Some(event) = event else { break };
            out.push(event);
        }
        out
    }
}

async fn connect_pair(data: &DataDir) -> Result<(Client, Client), String> {
    let commands = Client::connect(data, "forge-ui-agent")
        .await
        .map_err(|e| e.to_string())?;
    let events = Client::connect(data, "forge-ui-events")
        .await
        .map_err(|e| e.to_string())?;
    Ok((commands, events))
}

async fn worker(data: DataDir, mut rx: mpsc::UnboundedReceiver<LinkCommand>, queue: EventQueue) {
    push(&queue, PortEvent::Connection(PortConnection::Connecting));
    // The store keeps seqs monotonic across daemon restarts. The first subscription starts
    // at the daemon's present tail: old history loads explicitly per selected session, while
    // the stream carries only new events. A reconnect continues where this link's stream ended.
    let mut last_seq = None;
    loop {
        let pair = connect_pair(&data).await;
        let (commands, mut events) = match pair {
            Ok(pair) => pair,
            Err(err) => {
                push(
                    &queue,
                    PortEvent::Connection(PortConnection::Failed { message: err }),
                );
                tokio::time::sleep(CONNECT_RETRY).await;
                continue;
            }
        };
        let pid = commands.daemon_pid();
        push(
            &queue,
            PortEvent::Connection(PortConnection::Connected { pid }),
        );
        if last_seq.is_none() {
            match commands.status().await {
                Ok(status) => last_seq = status.last_seq,
                Err(err) => {
                    push(
                        &queue,
                        PortEvent::Connection(PortConnection::Failed {
                            message: format!("daemon status failed: {err}"),
                        }),
                    );
                    continue;
                }
            }
        }
        if let Err(err) = events.subscribe(last_seq, None).await {
            push(
                &queue,
                PortEvent::Connection(PortConnection::Failed {
                    message: format!("event subscription failed: {err}"),
                }),
            );
            continue;
        }
        let commands = Arc::new(commands);
        let term_input = spawn_term_writer(Arc::clone(&commands), Arc::clone(&queue));
        let session_saves = spawn_session_writer(Arc::clone(&commands), Arc::clone(&queue));
        loop {
            tokio::select! {
                command = rx.recv() => {
                    let Some(command) = command else { return };
                    if matches!(command, LinkCommand::Stop) { return; }
                    if let LinkCommand::TermInput { id, terminal, data } = command {
                        // Keystrokes go through one ordered writer, never one task per key.
                        let _ = term_input.send((id, terminal, data));
                        continue;
                    }
                    if matches!(command, LinkCommand::UpdateSession { .. }) {
                        let _ = session_saves.send(command);
                        continue;
                    }
                    if let LinkCommand::LoadTranscript { id, session } = &command {
                        let result = read_transcript(&data, *session)
                            .map(|events| PortOutcome::TranscriptLoaded { session: *session, events });
                        outcome(&queue, *id, PortOperation::LoadTranscript, result);
                        continue;
                    }
                    if let LinkCommand::TermSubscribe { id, terminal } = command {
                        spawn_term_subscribe(data.clone(), id, terminal, Arc::clone(&queue));
                        continue;
                    }
                    if let Some((id, port_outcome)) = kv_command(&data, &command) {
                        let operation = command.operation();
                        outcome(&queue, id, operation, Ok(port_outcome));
                    } else if !matches!(command, LinkCommand::SaveLastProject { .. } | LinkCommand::SaveProjectLayout { .. }) {
                        spawn_command(Arc::clone(&commands), command, Arc::clone(&queue));
                    }
                }
                event = events.next_event() => {
                    match event {
                        Ok((_, event)) => {
                            last_seq = Some(event.seq);
                            push(&queue, PortEvent::Daemon(event));
                        }
                        Err(err) => {
                            push(&queue, PortEvent::Connection(PortConnection::Failed {
                                message: format!("daemon event stream ended: {err}"),
                            }));
                            break;
                        }
                    }
                }
            }
        }
    }
}

/// The single writer for terminal input. Keys reach the shell in the order they were typed;
/// input already queued for the same terminal is sent as one write. Only failures report back.
fn spawn_term_writer(
    client: Arc<Client>,
    queue: EventQueue,
) -> tokio::sync::mpsc::UnboundedSender<(PortCommandId, TermId, Vec<u8>)> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(PortCommandId, TermId, Vec<u8>)>();
    tokio::spawn(async move {
        let mut held: Option<(PortCommandId, TermId, Vec<u8>)> = None;
        loop {
            let next = match held.take() {
                Some(item) => item,
                None => match rx.recv().await {
                    Some(item) => item,
                    None => return,
                },
            };
            let (id, terminal, mut data) = next;
            while let Ok(more) = rx.try_recv() {
                if more.1 == terminal {
                    data.extend_from_slice(&more.2);
                } else {
                    held = Some(more);
                    break;
                }
            }
            if let Err(err) = client.term_input(terminal, data).await {
                tracing::warn!(%err, "terminal input failed");
                outcome(&queue, id, PortOperation::TermInput, Err(err.to_string()));
            }
        }
    });
    tx
}

/// One terminal subscription owns one daemon connection, so streamed output never shares a
/// request/response channel with ordinary commands.
fn spawn_term_subscribe(data: DataDir, id: PortCommandId, terminal: TermId, queue: EventQueue) {
    tokio::spawn(async move {
        let attached = async {
            let client = Client::connect(&data, "forge-ui-terminal")
                .await
                .map_err(|err| err.to_string())?;
            let (_sub, next_seq, data) = client
                .term_subscribe(terminal)
                .await
                .map_err(|err| err.to_string())?;
            Ok::<_, String>((client, next_seq, data))
        };
        let (mut client, next_seq, data) = match attached.await {
            Ok(attached) => attached,
            Err(err) => {
                outcome(&queue, id, PortOperation::TermSubscribe, Err(err));
                return;
            }
        };
        outcome(
            &queue,
            id,
            PortOperation::TermSubscribe,
            Ok(PortOutcome::TerminalSubscribed {
                terminal,
                next_seq,
                data,
            }),
        );
        loop {
            match client.next_term_event().await {
                Ok((
                    _,
                    TermStream::Data {
                        terminal,
                        seq,
                        data,
                    },
                )) => {
                    push(
                        &queue,
                        PortEvent::TerminalData {
                            terminal,
                            seq,
                            data,
                        },
                    );
                }
                Ok((_, TermStream::Dropped { terminal })) => {
                    push(&queue, PortEvent::TerminalDropped { terminal });
                    break;
                }
                Err(_) => {
                    push(&queue, PortEvent::TerminalDropped { terminal });
                    break;
                }
            }
        }
    });
}

fn spawn_command(client: Arc<Client>, command: LinkCommand, queue: EventQueue) {
    tokio::spawn(run_command(client, command, queue));
}

fn spawn_session_writer(
    client: Arc<Client>,
    queue: EventQueue,
) -> mpsc::UnboundedSender<LinkCommand> {
    let (tx, mut rx) = mpsc::unbounded_channel::<LinkCommand>();
    tokio::spawn(async move {
        while let Some(command) = rx.recv().await {
            run_command(Arc::clone(&client), command, Arc::clone(&queue)).await;
        }
    });
    tx
}

async fn run_command(client: Arc<Client>, command: LinkCommand, queue: EventQueue) {
    let id = command.id();
    let operation = command.operation();
    {
        let started = std::time::Instant::now();
        let result = match command {
            LinkCommand::Stop => unreachable!("stop is handled by the worker"),
            LinkCommand::OpenProject { root, .. } => client
                .open_project(root)
                .await
                .map(|(project, branch)| PortOutcome::ProjectOpened { project, branch })
                .map_err(|e| e.to_string()),
            LinkCommand::ListProjects { .. } => client
                .list_projects()
                .await
                .map(|projects| PortOutcome::ProjectsListed { projects })
                .map_err(|e| e.to_string()),
            LinkCommand::ListSessions { project, .. } => client
                .list_sessions(project)
                .await
                .map(|sessions| PortOutcome::SessionsListed { project, sessions })
                .map_err(|e| e.to_string()),
            LinkCommand::CreateSession { project, .. } => client
                .create_session(project)
                .await
                .map(|session| PortOutcome::SessionCreated { session })
                .map_err(|e| e.to_string()),
            LinkCommand::StartTurn { start, .. } => client
                .start_turn(start)
                .await
                .map(|turn| PortOutcome::TurnStarted { turn })
                .map_err(|e| e.to_string()),
            LinkCommand::InterruptTurn { turn, .. } => client
                .interrupt_turn(turn)
                .await
                .map(|()| PortOutcome::TurnInterrupted { turn })
                .map_err(|e| e.to_string()),
            LinkCommand::Rewind {
                session,
                checkpoint,
                ..
            } => client
                .rewind(session, checkpoint)
                .await
                .map(|()| PortOutcome::Rewound {
                    session,
                    checkpoint,
                })
                .map_err(|e| e.to_string()),
            LinkCommand::Engines { set_updates, .. } => match set_updates {
                Some(on) => client.set_model_updates(on).await,
                None => client.engine_list().await,
            }
            .map(|(engines, model_updates)| PortOutcome::Engines {
                engines,
                model_updates,
            })
            .map_err(|e| e.to_string()),
            LinkCommand::AgentList { call, .. } => match call {
                AgentListCall::Read { agent, project } => {
                    client.read_agent_options(agent, project).await
                }
                AgentListCall::Add(agent) => client.add_agent(agent).await,
                AgentListCall::Remove(agent) => client.remove_agent(agent).await,
            }
            .map(|(engines, model_updates)| PortOutcome::Engines {
                engines,
                model_updates,
            })
            .map_err(|e| e.to_string()),
            LinkCommand::UpdateSession { session, patch, .. } => client
                .update_session(session, patch)
                .await
                .map(|session| PortOutcome::SessionUpdated { session })
                .map_err(|e| e.to_string()),
            LinkCommand::DeleteSession { session, .. } => client
                .delete_session(session)
                .await
                .map(|()| PortOutcome::SessionDeleted { session })
                .map_err(|e| e.to_string()),
            LinkCommand::TermOpen { spec, .. } => client
                .term_open(spec)
                .await
                .map(|terminal| PortOutcome::TerminalOpened { terminal })
                .map_err(|e| e.to_string()),
            LinkCommand::TermClose { terminal, .. } => client
                .term_close(terminal)
                .await
                .map(|()| PortOutcome::TerminalClosed { terminal })
                .map_err(|e| e.to_string()),
            LinkCommand::TermList { project, .. } => client
                .term_list(project)
                .await
                .map(|terminals| PortOutcome::TerminalsListed { project, terminals })
                .map_err(|e| e.to_string()),
            LinkCommand::TermInput { terminal, data, .. } => client
                .term_input(terminal, data)
                .await
                .map(|()| PortOutcome::TerminalWritten { terminal })
                .map_err(|e| e.to_string()),
            LinkCommand::TermResize { terminal, size, .. } => client
                .term_resize(terminal, size)
                .await
                .map(|()| PortOutcome::TerminalResized { terminal })
                .map_err(|e| e.to_string()),
            LinkCommand::TermSnapshot { terminal, .. } => client
                .term_snapshot(terminal)
                .await
                .map(|(next_seq, data)| PortOutcome::TerminalSnapshot {
                    terminal,
                    next_seq,
                    data,
                })
                .map_err(|e| e.to_string()),
            LinkCommand::Heads { lead, call, .. } => client
                .heads(None, Some(lead), call)
                .await
                .map(|reply| PortOutcome::Heads { lead, reply })
                .map_err(|e| e.to_string()),
            LinkCommand::Repo { request, .. } => client
                .repo(request.clone())
                .await
                .map(|reply| PortOutcome::Repo { request, reply })
                .map_err(|e| e.to_string()),
            LinkCommand::Index { call, .. } => client
                .index(call.clone())
                .await
                .map(|reply| PortOutcome::Index {
                    call: call.clone(),
                    reply,
                })
                .map_err(|e| e.to_string()),
            LinkCommand::LoadTranscript { .. }
            | LinkCommand::LoadLastProject { .. }
            | LinkCommand::SaveLastProject { .. }
            | LinkCommand::LoadProjectLayout { .. }
            | LinkCommand::SaveProjectLayout { .. }
            | LinkCommand::TermSubscribe { .. } => {
                unreachable!("store-backed commands are answered by the worker")
            }
        };
        crate::perf::log_request(&operation, started.elapsed());
        if let Err(error) = &result {
            tracing::warn!(?operation, %error, "daemon request failed");
        }
        outcome(&queue, id, operation, result);
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::path::Path;

    #[test]
    fn failed_command_reaches_the_ui_as_one_short_line() {
        let queue = std::sync::Arc::new(super::Outbox {
            events: std::sync::Mutex::new(std::collections::VecDeque::new()),
            repaint: std::sync::Mutex::new(None),
        });
        let refs: String = (0..40)
            .map(|n| format!("refs/forge/checkpoints/1/{n}\n"))
            .collect();
        let error = format!(
            "rejected: Internal: git: git update-ref: error: cannot lock ref '{refs}': unable to create directory"
        );
        super::outcome(
            &queue,
            PortCommandId(3),
            PortOperation::DeleteSession,
            Err(error),
        );
        let event = queue.events.lock().expect("queue").pop_front();
        let Some(PortEvent::Command {
            result: Err(shown), ..
        }) = event
        else {
            panic!("expected a failed command, got {event:?}");
        };
        assert!(!shown.contains('\n'), "{shown}");
        assert!(shown.chars().count() <= 161, "{shown}");
        assert!(shown.starts_with("rejected: Internal: git: git update-ref"));

        super::outcome(
            &queue,
            PortCommandId(4),
            PortOperation::DeleteSession,
            Err("daemon busy".to_owned()),
        );
        let event = queue.events.lock().expect("queue").pop_front();
        assert!(
            matches!(&event, Some(PortEvent::Command { result: Err(shown), .. }) if shown == "daemon busy"),
            "{event:?}"
        );
    }

    #[test]
    fn link_answers_load_last_project_from_the_kv() {
        let root = std::env::temp_dir().join(format!("forge-link-kv-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("tempdir");
        let data = DataDir::from_flag(&root).expect("data dir");
        let project_root = Path::new("/some/project");
        write_last_project(&data, project_root);
        let command = LinkCommand::LoadLastProject {
            id: PortCommandId(7),
        };
        let answered = kv_command(&data, &command);
        match answered {
            Some((PortCommandId(7), PortOutcome::LastProjectLoaded { root: Some(root) })) => {
                assert_eq!(root, project_root);
            }
            other => panic!("the link must answer LoadLastProject from the kv: {other:?}"),
        }
        // And the UI startup path with an empty store answers None, not an error.
        let empty =
            std::env::temp_dir().join(format!("forge-link-kv-empty-{}", std::process::id()));
        std::fs::create_dir_all(&empty).expect("tempdir");
        let data = DataDir::from_flag(&empty).expect("data dir");
        let answered = kv_command(&data, &command);
        assert!(
            matches!(
                answered,
                Some((_, PortOutcome::LastProjectLoaded { root: None }))
            ),
            "an empty kv answers with no root"
        );
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&empty);
    }
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;

    use forge_core::agent::AgentMode;
    use forge_core::engine::{Capabilities, EngineEvent, EngineKind, TurnEnd};
    use forge_core::ipc::EngineInfo;
    use forge_core::ipc_term::TermKind;
    use forge_daemon::turns::{DrivenTurn, TurnDriverError, TurnInterrupt};
    use forge_daemon::{DaemonConfig, TurnDriver};
    use forge_engines::backend::TurnRequest;
    use forge_store::SqliteStore;
    use tokio::sync::{mpsc, oneshot};

    use super::*;

    #[derive(Debug)]
    struct FlagInterrupt {
        interrupted: Arc<AtomicBool>,
    }

    impl TurnInterrupt for FlagInterrupt {
        fn interrupt(&self) {
            self.interrupted.store(true, Ordering::SeqCst);
        }
    }

    #[derive(Debug)]
    struct FakeDriver;

    impl TurnDriver for FakeDriver {
        fn engines<'a>(
            &'a self,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Vec<EngineInfo>> + Send + 'a>>
        {
            Box::pin(async move {
                [EngineKind::Claude, EngineKind::Codex]
                    .into_iter()
                    .map(|kind| EngineInfo {
                        kind,
                        command: format!("fake-{kind:?}").to_lowercase(),
                        installed: true,
                        version: None,
                        capabilities: Capabilities {
                            streaming_text: true,
                            thinking: false,
                            tool_calls: false,
                            usage: false,
                            exact_cost: false,
                            resume: true,
                            plan_usage: false,
                            effort: true,
                        },
                        models: Vec::new(),
                        models_source: None,
                        model_choices: Vec::new(),
                        acp: None,
                    })
                    .collect()
            })
        }

        fn start_turn<'a>(
            &'a self,
            project: &'a Path,
            _engine: EngineKind,
            req: TurnRequest,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<DrivenTurn, TurnDriverError>> + Send + 'a>,
        > {
            Box::pin(async move {
                let (tx, rx) = mpsc::channel(8);
                let interrupted = Arc::new(AtomicBool::new(false));
                let turn_interrupted = Arc::clone(&interrupted);
                if req.prompt.contains("HANG_HEAD") {
                    std::fs::write(project.join("closed-head-diff.txt"), "closed head diff\n")
                        .expect("head fixture write");
                }
                tokio::spawn(async move {
                    if req.prompt.contains("SPAWN_HEAD")
                        && let Some(attach) = req.mcp.clone()
                        && let Ok(client) = Client::connect(
                            &forge_paths::DataDir::from_flag(&attach.data_dir)
                                .expect("mcp data dir"),
                            "hydra-link-fake",
                        )
                        .await
                    {
                        // This is the same daemon boundary the MCP server uses: the lead's
                        // turn-scoped capability creates the head, never a user token.
                        let create =
                            forge_core::hydra::HeadCall::Create(forge_core::hydra::CreateHead {
                                role: forge_core::hydra::RoleId::try_from("worker")
                                    .expect("worker role"),
                                brief: "HANG_HEAD".to_owned(),
                                name: Some("link-ui".to_owned()),
                            });
                        let _ = client.heads(Some(attach.cap), None, create).await;
                    }
                    if req.prompt.contains("HANG_HEAD") {
                        while !interrupted.load(Ordering::SeqCst) {
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        }
                    } else {
                        let _ = tx
                            .send(EngineEvent::TextDelta {
                                text: "1. first step
2. second step"
                                    .to_owned(),
                            })
                            .await;
                    }
                    let outcome = if interrupted.load(Ordering::SeqCst) {
                        TurnEnd::Interrupted
                    } else {
                        TurnEnd::Completed { exit_code: Some(0) }
                    };
                    let _ = tx.send(EngineEvent::Exited { outcome }).await;
                });
                Ok(DrivenTurn {
                    events: rx,
                    interrupt: Arc::new(FlagInterrupt {
                        interrupted: turn_interrupted,
                    }),
                })
            })
        }
    }

    struct InProcessDaemon {
        stop: Option<oneshot::Sender<()>>,
        thread: Option<JoinHandle<()>>,
    }

    impl InProcessDaemon {
        fn start(data: &DataDir) -> Self {
            let (stop, stop_rx) = oneshot::channel::<()>();
            let data = data.clone();
            let thread = std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("runtime");
                let store = SqliteStore::open(&data.db_path()).expect("store");
                let mut config = DaemonConfig::new(data);
                config.idle_exit = None;
                config.turn_driver = Some(Arc::new(FakeDriver));
                let _ = rt.block_on(forge_daemon::serve(config, Arc::new(store), async move {
                    let _ = stop_rx.await;
                }));
            });
            Self {
                stop: Some(stop),
                thread: Some(thread),
            }
        }
    }

    impl Drop for InProcessDaemon {
        fn drop(&mut self) {
            if let Some(stop) = self.stop.take() {
                let _ = stop.send(());
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn scratch(name: &str) -> DataDir {
        let exe = std::env::current_exe().expect("test exe");
        let root = exe
            .parent()
            .expect("deps dir")
            .join("forge-app-scratch")
            .join(name);
        let _ = std::fs::remove_dir_all(&root);
        DataDir::from_flag(&root).expect("data dir")
    }

    fn wait_for_outcome(port: &mut AgentLink, operation: PortOperation) -> PortOutcome {
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut held = Vec::new();
        while Instant::now() < deadline {
            for event in port.drain_events(Duration::from_millis(2)) {
                if let PortEvent::Command {
                    operation: op,
                    result: Ok(outcome),
                    ..
                } = &event
                    && *op == operation
                {
                    return outcome.clone();
                }
                held.push(event);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no {operation:?} outcome; saw {} other events", held.len());
    }

    #[test]
    fn agent_link_roundtrips_open_project_and_start_turn() {
        let data = scratch("agent_link_roundtrip");
        let _daemon = InProcessDaemon::start(&data);
        let project_root = data.root().join("project");
        std::fs::create_dir_all(&project_root).expect("project dir");
        let mut port = AgentLink::connect(&data);

        let mut connected = false;
        let deadline = Instant::now() + Duration::from_secs(10);
        while !connected && Instant::now() < deadline {
            connected = port
                .drain_events(Duration::from_millis(2))
                .iter()
                .any(|e| matches!(e, PortEvent::Connection(PortConnection::Connected { .. })));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(connected, "agent link did not connect");

        port.open_project(project_root);
        let opened = wait_for_outcome(&mut port, PortOperation::OpenProject);
        let PortOutcome::ProjectOpened { project, .. } = opened else {
            panic!("wrong open outcome");
        };

        port.create_session(project.id);
        let created = wait_for_outcome(&mut port, PortOperation::CreateSession);
        let PortOutcome::SessionCreated { session } = created else {
            panic!("wrong create outcome");
        };

        port.start_turn(StartTurn {
            session: session.session.id,
            prompt: "say ok".to_owned(),
            mode: AgentMode::Build,
            engine: EngineKind::Claude,
            model: None,
            effort: None,
            attachments: Vec::new(),
            approves_plan: None,
            acp: None,
        });
        let started = wait_for_outcome(&mut port, PortOperation::StartTurn);
        assert!(matches!(started, PortOutcome::TurnStarted { turn } if turn.0 > 0));
    }

    #[test]
    fn quick_session_saves_land_in_the_order_they_were_made() {
        use forge_core::agent::SessionPatch;

        let data = scratch("agent_link_save_order");
        let _daemon = InProcessDaemon::start(&data);
        let project_root = data.root().join("project");
        std::fs::create_dir_all(&project_root).expect("project dir");
        let mut port = AgentLink::connect(&data);
        port.open_project(project_root);
        let PortOutcome::ProjectOpened { project, .. } =
            wait_for_outcome(&mut port, PortOperation::OpenProject)
        else {
            panic!("wrong open outcome");
        };
        port.create_session(project.id);
        let PortOutcome::SessionCreated { session } =
            wait_for_outcome(&mut port, PortOperation::CreateSession)
        else {
            panic!("wrong create outcome");
        };
        let session = session.session.id;

        let saves = 40;
        for n in 0..saves {
            port.update_session(
                session,
                SessionPatch {
                    title: Some(format!("t{n}")),
                    settings: None,
                },
            );
        }
        let mut answered = 0;
        let deadline = Instant::now() + Duration::from_secs(15);
        while answered < saves && Instant::now() < deadline {
            answered += port
                .drain_events(Duration::from_millis(2))
                .iter()
                .filter(|event| {
                    matches!(
                        event,
                        PortEvent::Command {
                            operation: PortOperation::UpdateSession,
                            ..
                        }
                    )
                })
                .count();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(answered, saves, "every save answered");

        port.update_session(
            session,
            SessionPatch {
                title: None,
                settings: None,
            },
        );
        let PortOutcome::SessionUpdated { session: row } =
            wait_for_outcome(&mut port, PortOperation::UpdateSession)
        else {
            panic!("wrong update outcome");
        };
        assert_eq!(
            row.session.title,
            format!("t{}", saves - 1),
            "the newest save wins"
        );
    }

    #[test]
    fn agent_link_terminal_echo_reaches_model() {
        let data = scratch("agent_link_terminal_echo");
        let _daemon = InProcessDaemon::start(&data);
        let project_root = data.root().join("terminal-project");
        std::fs::create_dir_all(&project_root).expect("project dir");
        let mut port = AgentLink::connect(&data);

        port.open_project(project_root.clone());
        let opened = wait_for_outcome(&mut port, PortOperation::OpenProject);
        let PortOutcome::ProjectOpened { project, .. } = opened else {
            panic!("wrong open outcome");
        };
        port.term_open(TermSpec {
            project: project.id,
            cwd: project_root,
            kind: TermKind::Shell,
            size: TermSize { cols: 80, rows: 24 },
            command: None,
            opened_by: None,
        });
        let opened = wait_for_outcome(&mut port, PortOperation::TermOpen);
        let PortOutcome::TerminalOpened { terminal } = opened else {
            panic!("wrong terminal-open outcome");
        };
        let terminal = terminal.id;
        port.term_subscribe(terminal);

        let mut model = forge_term::TermModel::new(forge_term::TermSize::new(80, 24), 200);
        let mut sent_command = false;
        let command: &[u8] = if cfg!(windows) {
            b"[Console]::WriteLine([string][char]104 + [string][char]105)\r"
        } else {
            b"printf '\\150\\151\\n'\r"
        };
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut saw_hi = false;
        while Instant::now() < deadline && !saw_hi {
            for event in port.drain_events(Duration::from_millis(2)) {
                match event {
                    PortEvent::Command {
                        operation: PortOperation::TermSubscribe,
                        result: Ok(PortOutcome::TerminalSubscribed { data, .. }),
                        ..
                    } => {
                        model.feed(&data);
                        for reply in model.take_pty_writes() {
                            port.term_input(terminal, reply);
                        }
                        if !sent_command {
                            port.term_input(terminal, command.to_vec());
                            sent_command = true;
                        }
                    }
                    PortEvent::TerminalData { data, .. } => {
                        model.feed(&data);
                        for reply in model.take_pty_writes() {
                            port.term_input(terminal, reply);
                        }
                    }
                    _ => {}
                }
            }
            let text = model
                .visible_rows()
                .iter()
                .flat_map(|row| row.runs.iter())
                .map(|run| run.text.as_str())
                .collect::<String>();
            saw_hi = text.contains("hi");
            if !saw_hi {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert!(sent_command, "the terminal subscription never attached");
        assert!(saw_hi, "the shell output never reached the terminal model");
        port.term_close(terminal);
        let closed = wait_for_outcome(&mut port, PortOperation::TermClose);
        assert!(matches!(closed, PortOutcome::TerminalClosed { .. }));
    }

    fn git(repo: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(repo)
            .output()
            .expect("git runs");
        assert!(out.status.success(), "git {args:?} failed");
    }

    const SIGNAL_CEILING_S: u64 = 60;

    /// Pump drained port events into the state until `done` or the deadline.
    fn pump(
        port: &mut AgentLink,
        state: &mut forge_ui::agent::state::AgentState,
        seconds: u64,
        done: impl Fn(&forge_ui::agent::state::AgentState) -> bool,
    ) -> bool {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < deadline {
            for event in port.drain_events(Duration::from_millis(2)) {
                state.apply(&event);
            }
            if done(state) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        done(state)
    }

    fn pump_shell(
        ctx: &egui::Context,
        shell: &mut forge_ui::Shell,
        seconds: u64,
        done: impl Fn(&forge_ui::agent::state::AgentState) -> bool,
    ) -> bool {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let mut time = 0.0;
        while Instant::now() < deadline {
            time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1440.0, 900.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            let mut full = ctx.run_ui(input, |ui| {
                shell.show(ui);
            });
            full.textures_delta.clear();
            if done(shell.agent_state()) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        done(shell.agent_state())
    }

    #[test]
    fn transcript_survives_restart() {
        let data = scratch("transcript_restart");
        let _daemon = InProcessDaemon::start(&data);
        let project_root = data.root().join("restart-project");
        std::fs::create_dir_all(&project_root).expect("project dir");

        let session = {
            let mut port = AgentLink::connect(&data);
            let mut state = forge_ui::agent::state::AgentState::default();
            port.open_project(project_root.clone());
            assert!(
                pump(&mut port, &mut state, 15, |s| s.project.is_some()),
                "project never opened"
            );
            let project = state.project.as_ref().expect("project").id;
            port.create_session(project);
            assert!(
                pump(&mut port, &mut state, 10, |s| s.selected.is_some()),
                "session never created"
            );
            let session = state.selected.expect("selected");
            let settings = state
                .sessions
                .iter()
                .find(|row| row.session.id == session)
                .map(|row| row.settings.clone())
                .unwrap_or_default();
            port.start_turn(forge_ui::agent::state::build_start_turn(
                session,
                "say hello".to_owned(),
                &settings,
                Vec::new(),
                None,
            ));
            assert!(
                pump(&mut port, &mut state, 20, |s| {
                    s.session_ui
                        .get(&session)
                        .map(|ui| ui.model.blocks().len() >= 2)
                        .unwrap_or(false)
                }),
                "the first run never folded a transcript"
            );
            session
        };

        let ctx = egui::Context::default();
        let mut shell = forge_ui::Shell::new(&ctx);
        shell.set_port(Box::new(AgentLink::connect(&data)));
        shell.open_project(project_root);
        assert!(
            pump_shell(&ctx, &mut shell, 20, |state| {
                state
                    .session_ui
                    .get(&session)
                    .map(|ui| !ui.model.blocks().is_empty())
                    .unwrap_or(false)
            }),
            "selecting the persisted session after restart must reload its transcript"
        );
    }

    #[test]
    fn agentic_flow_with_fake_engine() {
        use forge_core::agent::SessionPatch;
        use forge_ui::transcript::Block;

        let data = scratch("agentic_flow");
        let _daemon = InProcessDaemon::start(&data);
        let project_root = data.root().join("flow-project");
        std::fs::create_dir_all(&project_root).expect("project dir");
        git(&project_root, &["init", "-b", "main"]);
        git(&project_root, &["config", "user.email", "test@example.com"]);
        git(&project_root, &["config", "user.name", "test"]);
        std::fs::write(project_root.join("tracked.txt"), "one").expect("write");
        git(&project_root, &["add", "tracked.txt"]);
        git(&project_root, &["commit", "-m", "initial"]);

        let mut port = AgentLink::connect(&data);
        let mut state = forge_ui::agent::state::AgentState::default();

        port.open_project(project_root.clone());
        assert!(
            pump(&mut port, &mut state, 15, |s| s.project.is_some()),
            "project never opened"
        );
        port.list_sessions(state.project.as_ref().expect("project").id);
        port.engines();
        assert!(
            pump(&mut port, &mut state, 10, |s| !s.engines.is_empty()),
            "the daemon engines reply never populated the composer state"
        );
        let claude = state
            .engine(EngineKind::Claude)
            .expect("the fake Claude engine is in composer state");
        assert!(forge_ui::agent::state::effort_visible(Some(claude)));
        assert!(!forge_ui::agent::state::effort_levels(Some(claude)).is_empty());

        let project = state.project.as_ref().expect("project").id;
        port.create_session(project);
        assert!(
            pump(&mut port, &mut state, 10, |s| s.selected.is_some()),
            "session never created"
        );
        let session = state.selected.expect("selected");

        // Plan turn → ends; the transcript folds a plan card.
        let settings = state
            .sessions
            .iter()
            .find(|row| row.session.id == session)
            .map(|row| row.settings.clone())
            .unwrap_or_default();
        let mut plan = settings.clone();
        plan.mode = AgentMode::Plan;
        port.start_turn(forge_ui::agent::state::build_start_turn(
            session,
            "plan the thing".to_owned(),
            &plan,
            Vec::new(),
            None,
        ));
        let plan_done = pump(&mut port, &mut state, 20, |s| {
            s.session_ui
                .get(&session)
                .map(|ui| {
                    ui.model
                        .blocks()
                        .iter()
                        .any(|block| matches!(block, Block::PlanCard { .. }))
                })
                .unwrap_or(false)
        });
        assert!(plan_done, "no plan card folded from the plan turn");

        // Approve: a Build turn with approves_plan goes out and ends.
        let plan_turn_n = state
            .session_ui
            .get(&session)
            .and_then(|ui| {
                ui.model.blocks().iter().find_map(|block| match block {
                    Block::PlanCard { turn_n, .. } => Some(*turn_n),
                    _ => None,
                })
            })
            .expect("plan card turn");
        port.start_turn(forge_ui::agent::state::build_start_turn(
            session,
            "Build the approved plan.".to_owned(),
            &settings,
            Vec::new(),
            Some(plan_turn_n),
        ));
        let build_done = pump(&mut port, &mut state, 20, |s| {
            s.session_ui
                .get(&session)
                .map(|ui| ui.running_turn.is_none() && ui.model.blocks().len() >= 4)
                .unwrap_or(false)
        });
        assert!(build_done, "build turn did not complete");

        // Rewind to the checkpoint after the first turn: confirm sends rewind.
        let rewind_checkpoint = state
            .sessions
            .iter()
            .find(|row| row.session.id == session)
            .and_then(|row| row.checkpoint);
        if let Some(checkpoint) = rewind_checkpoint {
            port.rewind(session, checkpoint);
            let outcome = wait_for_outcome(&mut port, PortOperation::Rewind);
            assert!(
                matches!(outcome, PortOutcome::Rewound { session: s, .. } if s == session),
                "rewind round-trips"
            );
        } else {
            panic!("no checkpoint row reached the sidebar state");
        }

        // Settings persistence: patch mode to Ask and read it back.
        let mut ask = settings.clone();
        ask.mode = AgentMode::Ask;
        port.update_session(
            session,
            SessionPatch {
                title: None,
                settings: Some(ask),
            },
        );
        let updated = wait_for_outcome(&mut port, PortOperation::UpdateSession);
        assert!(
            matches!(
                updated,
                PortOutcome::SessionUpdated { session: ref row } if row.settings.mode == AgentMode::Ask
            ),
            "session settings persist per session"
        );
    }

    #[test]
    fn hydra_link_pair_turn_spawns_head_and_interrupt_pauses() {
        use forge_core::agent::SessionPatch;
        use forge_core::hydra::{HeadCall, HeadPhase, RecipeId};

        let data = scratch("hydra_link_pair");
        let _daemon = InProcessDaemon::start(&data);
        let project_root = data.root().join("hydra-project");
        std::fs::create_dir_all(&project_root).expect("project dir");
        git(&project_root, &["init", "-b", "main"]);
        git(&project_root, &["config", "user.email", "test@example.com"]);
        git(&project_root, &["config", "user.name", "test"]);
        std::fs::write(project_root.join("tracked.txt"), "one").expect("write");
        git(&project_root, &["add", "tracked.txt"]);
        git(&project_root, &["commit", "-m", "initial"]);

        let mut port = AgentLink::connect(&data);
        let mut state = forge_ui::agent::state::AgentState::default();
        port.open_project(project_root);
        assert!(
            pump(&mut port, &mut state, SIGNAL_CEILING_S, |s| s
                .project
                .is_some()),
            "project never opened"
        );
        port.create_session(state.project.as_ref().expect("project").id);
        assert!(
            pump(&mut port, &mut state, SIGNAL_CEILING_S, |s| s
                .selected
                .is_some()),
            "session never created"
        );
        let lead = state.selected.expect("lead session");
        let mut settings = state
            .sessions
            .iter()
            .find(|row| row.session.id == lead)
            .map(|row| row.settings.clone())
            .unwrap_or_default();
        settings.pair = Some(RecipeId::try_from("opus-codex").expect("recipe"));
        port.update_session(
            lead,
            SessionPatch {
                title: None,
                settings: Some(settings.clone()),
            },
        );
        assert!(
            pump(&mut port, &mut state, SIGNAL_CEILING_S, |s| {
                s.sessions
                    .iter()
                    .find(|row| row.session.id == lead)
                    .is_some_and(|row| row.settings.pair.is_some())
            }),
            "pair setting never persisted"
        );

        port.start_turn(forge_ui::agent::state::build_start_turn(
            lead,
            "SPAWN_HEAD".to_owned(),
            &settings,
            Vec::new(),
            None,
        ));
        assert!(
            pump(&mut port, &mut state, SIGNAL_CEILING_S, |s| {
                s.heads.get(&lead).is_some_and(|model| {
                    model
                        .rows()
                        .any(|head| head.row.phase == HeadPhase::Running)
                })
            }),
            "the lead turn never spawned a running head into UI state"
        );
        let head = state
            .heads
            .get(&lead)
            .and_then(|model| model.rows().next())
            .expect("head row")
            .row
            .id;
        assert!(
            state.sessions.iter().all(|row| row.session.id == lead),
            "the implementation-detail head session leaked into the sidebar: {:?}",
            state.sessions
        );

        port.head_call(lead, HeadCall::Interrupt { head });
        assert!(
            pump(&mut port, &mut state, 15, |s| {
                s.heads
                    .get(&lead)
                    .and_then(|model| model.head(head))
                    .is_some_and(|head| head.row.phase == HeadPhase::Paused)
            }),
            "interrupt did not pause the head in UI state"
        );
    }

    #[test]
    fn diff_view_opens_for_closed_head() {
        use forge_core::agent::SessionPatch;
        use forge_core::hydra::{HeadCall, HeadPhase, RecipeId};

        let data = scratch("hydra_closed_head_diff");
        let _daemon = InProcessDaemon::start(&data);
        let project_root = data.root().join("hydra-project");
        std::fs::create_dir_all(&project_root).expect("project dir");
        git(&project_root, &["init", "-b", "main"]);
        git(&project_root, &["config", "user.email", "test@example.com"]);
        git(&project_root, &["config", "user.name", "test"]);
        std::fs::write(project_root.join("tracked.txt"), "one").expect("write");
        git(&project_root, &["add", "tracked.txt"]);
        git(&project_root, &["commit", "-m", "initial"]);

        let mut port = AgentLink::connect(&data);
        let mut state = forge_ui::agent::state::AgentState::default();
        port.open_project(project_root);
        assert!(
            pump(&mut port, &mut state, SIGNAL_CEILING_S, |s| s
                .project
                .is_some()),
            "project never opened"
        );
        port.create_session(state.project.as_ref().expect("project").id);
        assert!(
            pump(&mut port, &mut state, SIGNAL_CEILING_S, |s| s
                .selected
                .is_some()),
            "session never created"
        );
        let lead = state.selected.expect("lead session");
        let mut settings = state
            .sessions
            .iter()
            .find(|row| row.session.id == lead)
            .map(|row| row.settings.clone())
            .unwrap_or_default();
        settings.pair = Some(RecipeId::try_from("opus-codex").expect("recipe"));
        port.update_session(
            lead,
            SessionPatch {
                title: None,
                settings: Some(settings.clone()),
            },
        );
        assert!(
            pump(&mut port, &mut state, SIGNAL_CEILING_S, |s| {
                s.sessions
                    .iter()
                    .find(|row| row.session.id == lead)
                    .is_some_and(|row| row.settings.pair.is_some())
            }),
            "pair setting never persisted"
        );
        port.start_turn(forge_ui::agent::state::build_start_turn(
            lead,
            "SPAWN_HEAD".to_owned(),
            &settings,
            Vec::new(),
            None,
        ));
        assert!(
            pump(&mut port, &mut state, SIGNAL_CEILING_S, |s| {
                s.heads.get(&lead).is_some_and(|model| {
                    model
                        .rows()
                        .any(|head| head.row.phase == HeadPhase::Running)
                })
            }),
            "the lead turn never spawned a running head into UI state"
        );
        let head = state
            .heads
            .get(&lead)
            .and_then(|model| model.rows().next())
            .expect("head row")
            .row
            .id;

        port.head_call(
            lead,
            HeadCall::Close {
                head,
                discard: true,
            },
        );
        assert!(
            pump(&mut port, &mut state, SIGNAL_CEILING_S, |s| {
                s.heads
                    .get(&lead)
                    .and_then(|model| model.head(head))
                    .is_some_and(|head| head.row.phase == HeadPhase::Closed)
            }),
            "close did not reach UI state"
        );

        port.head_call(lead, HeadCall::Diff { head });
        assert!(
            pump(&mut port, &mut state, SIGNAL_CEILING_S, |s| {
                s.diff_view.as_ref().is_some_and(|view| view.head() == head)
            }),
            "closed-head diff never opened in UI state; error: {:?}",
            state
                .session_ui
                .get(&lead)
                .and_then(|ui| ui.last_error.as_deref())
        );
        let view = state.diff_view.as_ref().expect("diff view");
        assert!(
            view.files()
                .iter()
                .any(|file| file.path == "closed-head-diff.txt"),
            "closed-head diff files: {:?}",
            view.files()
        );
        assert!(
            view.patch().contains("+closed head diff"),
            "closed-head patch: {}",
            view.patch()
        );
    }

    fn repo_result(port: &mut AgentLink) -> forge_core::ipc_repo::RepoOutcome {
        let outcome = wait_for_outcome(port, PortOperation::Repo);
        let PortOutcome::Repo { reply, .. } = outcome else {
            panic!("wrong repo outcome");
        };
        reply.result.expect("repo command failed")
    }

    #[test]
    fn agent_link_stage_hunk_commit_leaves_status_clean() {
        use forge_core::ipc_repo::{DiffSide, HunkRef, RepoOutcome, RepoRequest, StageOp};

        let data = scratch("agent_link_repo_hunk_commit");
        let _daemon = InProcessDaemon::start(&data);
        let project_root = data.root().join("repo-project");
        std::fs::create_dir_all(&project_root).expect("project dir");
        git(&project_root, &["init", "-b", "main"]);
        git(&project_root, &["config", "user.email", "test@example.com"]);
        git(&project_root, &["config", "user.name", "test"]);
        std::fs::write(
            project_root.join("tracked.txt"),
            "one
two
three
",
        )
        .expect("write");
        git(&project_root, &["add", "tracked.txt"]);
        git(&project_root, &["commit", "-m", "initial"]);

        let mut port = AgentLink::connect(&data);
        port.open_project(project_root.clone());
        let opened = wait_for_outcome(&mut port, PortOperation::OpenProject);
        let PortOutcome::ProjectOpened { project, .. } = opened else {
            panic!("wrong open outcome");
        };

        std::fs::write(
            project_root.join("tracked.txt"),
            "one
TWO changed
three
",
        )
        .expect("modify fixture");
        port.repo(RepoRequest::Diff {
            project: project.id,
            path: "tracked.txt".to_owned(),
            side: DiffSide::Unstaged,
        });
        let diff_outcome = repo_result(&mut port);
        let RepoOutcome::Diff(diff) = diff_outcome else {
            panic!("wrong diff outcome");
        };
        let first = diff.hunks.first().expect("fixture hunk");
        let hunk = HunkRef {
            path: diff.path.clone(),
            side: diff.side,
            hash: first.hash.clone(),
        };

        port.repo(RepoRequest::Stage {
            project: project.id,
            mutation: StageOp::StageHunk { hunk },
        });
        assert!(
            matches!(repo_result(&mut port), RepoOutcome::Changed(_)),
            "stage hunk did not complete through the UI port"
        );
        port.repo(RepoRequest::Commit {
            project: project.id,
            message: "stage one hunk".to_owned(),
        });
        assert!(
            matches!(repo_result(&mut port), RepoOutcome::Committed { .. }),
            "commit did not complete through the UI port"
        );

        port.repo(RepoRequest::Status {
            project: project.id,
        });
        let status = repo_result(&mut port);
        let RepoOutcome::Status(status) = status else {
            panic!("wrong status outcome");
        };
        assert!(
            status.entries.is_empty(),
            "staging the only hunk then committing must leave a clean tree: {:?}",
            status.entries
        );
    }

    #[test]
    fn agent_link_reads_head_and_checkpoint_blobs() {
        use forge_core::ipc_repo::{RepoBlobRef, RepoOutcome, RepoRequest};

        let data = scratch("agent_link_repo_blobs");
        let _daemon = InProcessDaemon::start(&data);
        let project_root = data.root().join("repo-project");
        std::fs::create_dir_all(&project_root).expect("project dir");
        git(&project_root, &["init", "-b", "main"]);
        git(&project_root, &["config", "user.email", "test@example.com"]);
        git(&project_root, &["config", "user.name", "test"]);
        std::fs::write(project_root.join("main.rs"), "fn main() {}\n").expect("write base");
        git(&project_root, &["add", "main.rs"]);
        git(&project_root, &["commit", "-m", "initial"]);
        let initial = std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&project_root)
            .output()
            .expect("git rev-parse runs");
        assert!(initial.status.success(), "git rev-parse failed");
        let initial = String::from_utf8(initial.stdout)
            .expect("oid utf8")
            .trim()
            .to_owned();
        std::fs::write(
            project_root.join("main.rs"),
            "fn main() {}\n// agent addition\n",
        )
        .expect("write agent version");
        git(&project_root, &["add", "main.rs"]);
        git(&project_root, &["commit", "-m", "agent snapshot"]);
        git(
            &project_root,
            &["update-ref", "refs/forge/checkpoints/7/1", "HEAD"],
        );
        git(&project_root, &["reset", "--hard", &initial]);

        let mut port = AgentLink::connect(&data);
        port.open_project(project_root.clone());
        let opened = wait_for_outcome(&mut port, PortOperation::OpenProject);
        let PortOutcome::ProjectOpened { project, .. } = opened else {
            panic!("wrong open outcome");
        };

        port.repo(RepoRequest::Blob {
            project: project.id,
            reference: RepoBlobRef::Head,
            path: "main.rs".to_owned(),
        });
        let head = repo_result(&mut port);
        assert!(
            matches!(
                &head,
                RepoOutcome::Blob { data, .. } if data == b"fn main() {}\n"
            ),
            "HEAD blob did not round-trip through daemon repo IPC: {head:?}"
        );

        port.repo(RepoRequest::Blob {
            project: project.id,
            reference: RepoBlobRef::Checkpoint {
                session: forge_core::SessionId(7),
                checkpoint: 1,
            },
            path: "main.rs".to_owned(),
        });
        let checkpoint = repo_result(&mut port);
        assert!(
            matches!(
                &checkpoint,
                RepoOutcome::Blob { data, .. } if data == b"fn main() {}\n// agent addition\n"
            ),
            "checkpoint blob did not round-trip through daemon repo IPC: {checkpoint:?}"
        );
    }
}
