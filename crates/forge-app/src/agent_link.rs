//! `AgentPort` over the daemon IPC client. The UI sends commands into a channel; a worker
//! task waits on the daemon, so the UI thread never blocks on IPC.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use forge_core::agent::{StartTurn, TurnId};
use forge_core::{ProjectId, SessionId};
use forge_daemon::client::Client;
use forge_paths::DataDir;
use forge_ui::agent::{
    AgentPort, DRAIN_MAX_EVENTS, PortCommandId, PortConnection, PortEvent, PortOperation,
    PortOutcome,
};
use tokio::sync::mpsc;

const CONNECT_RETRY: Duration = Duration::from_millis(250);

enum LinkCommand {
    Stop,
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
    },
}

impl LinkCommand {
    fn operation(&self) -> PortOperation {
        match self {
            LinkCommand::Stop => PortOperation::OpenProject,
            LinkCommand::OpenProject { .. } => PortOperation::OpenProject,
            LinkCommand::ListSessions { .. } => PortOperation::ListSessions,
            LinkCommand::CreateSession { .. } => PortOperation::CreateSession,
            LinkCommand::StartTurn { .. } => PortOperation::StartTurn,
            LinkCommand::InterruptTurn { .. } => PortOperation::InterruptTurn,
            LinkCommand::Rewind { .. } => PortOperation::Rewind,
            LinkCommand::Engines { .. } => PortOperation::Engines,
        }
    }

    fn id(&self) -> PortCommandId {
        match *self {
            LinkCommand::Stop => PortCommandId(0),
            LinkCommand::OpenProject { id, .. }
            | LinkCommand::ListSessions { id, .. }
            | LinkCommand::CreateSession { id, .. }
            | LinkCommand::StartTurn { id, .. }
            | LinkCommand::InterruptTurn { id, .. }
            | LinkCommand::Rewind { id, .. }
            | LinkCommand::Engines { id } => id,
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
            result,
        },
    );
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
        self.issue(|id| LinkCommand::Engines { id })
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
        if let Err(err) = events.subscribe(None, None).await {
            push(
                &queue,
                PortEvent::Connection(PortConnection::Failed {
                    message: format!("event subscription failed: {err}"),
                }),
            );
            continue;
        }
        let commands = Arc::new(commands);
        loop {
            tokio::select! {
                command = rx.recv() => {
                    let Some(command) = command else { return };
                    if matches!(command, LinkCommand::Stop) { return; }
                    spawn_command(Arc::clone(&commands), command, Arc::clone(&queue));
                }
                event = events.next_event() => {
                    match event {
                        Ok((_, event)) => push(&queue, PortEvent::Daemon(event)),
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

fn spawn_command(client: Arc<Client>, command: LinkCommand, queue: EventQueue) {
    let id = command.id();
    let operation = command.operation();
    tokio::spawn(async move {
        let result = match command {
            LinkCommand::Stop => unreachable!("stop is handled by the worker"),
            LinkCommand::OpenProject { root, .. } => client
                .open_project(root)
                .await
                .map(|(project, branch)| PortOutcome::ProjectOpened { project, branch })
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
            LinkCommand::Engines { .. } => client
                .engines()
                .await
                .map(|engines| PortOutcome::Engines { engines })
                .map_err(|e| e.to_string()),
        };
        outcome(&queue, id, operation, result);
    });
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Instant;

    use forge_core::agent::AgentMode;
    use forge_core::engine::{Capabilities, EngineEvent, EngineKind, TurnEnd};
    use forge_core::ipc::EngineInfo;
    use forge_daemon::turns::{DrivenTurn, TurnDriverError, TurnInterrupt};
    use forge_daemon::{DaemonConfig, TurnDriver};
    use forge_engines::backend::TurnRequest;
    use forge_store::SqliteStore;
    use tokio::sync::{mpsc, oneshot};

    use super::*;

    struct NoopInterrupt;
    impl TurnInterrupt for NoopInterrupt {
        fn interrupt(&self) {}
    }

    #[derive(Debug)]
    struct FakeDriver;

    impl TurnDriver for FakeDriver {
        fn engines<'a>(
            &'a self,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Vec<EngineInfo>> + Send + 'a>>
        {
            Box::pin(async move {
                vec![EngineInfo {
                    kind: EngineKind::Claude,
                    command: "fake-claude".to_owned(),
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
                        effort: false,
                    },
                    model_choices: Vec::new(),
                }]
            })
        }

        fn start_turn<'a>(
            &'a self,
            _project: &'a Path,
            _engine: EngineKind,
            _req: TurnRequest,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<DrivenTurn, TurnDriverError>> + Send + 'a>,
        > {
            Box::pin(async move {
                let (tx, rx) = mpsc::channel(8);
                tokio::spawn(async move {
                    let _ = tx
                        .send(EngineEvent::TextDelta {
                            text: "ok".to_owned(),
                        })
                        .await;
                    let _ = tx
                        .send(EngineEvent::Exited {
                            outcome: TurnEnd::Completed { exit_code: Some(0) },
                        })
                        .await;
                });
                Ok(DrivenTurn {
                    events: rx,
                    interrupt: Arc::new(NoopInterrupt),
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
        });
        let started = wait_for_outcome(&mut port, PortOperation::StartTurn);
        assert!(matches!(started, PortOutcome::TurnStarted { turn } if turn.0 > 0));
    }
}
