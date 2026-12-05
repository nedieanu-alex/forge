//! Agent turns owned by the daemon: validation at the IPC edge, one running turn per
//! session, ordered persisted events, resume tokens, interrupts, checkpoints and rewind.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use forge_core::acp::{AcpSelection, AgentId, UserAgent};
use forge_core::agent::{
    AgentEvent, AgentMode, SessionPatch, SessionRow, StartTurn, TurnCompletion, TurnId, TurnRow,
};
use forge_core::browser::BrowserAccess;
use forge_core::engine::{
    EngineErrorKind, EngineEvent, EngineKind, ResumeToken, TokenUsage, TurnEnd,
};
use forge_core::hydra::{HeadSlug, McpScope, UiAccess, builtin_recipe};
use forge_core::ipc::EngineInfo;
use forge_core::title::{DEFAULT_SESSION_TITLE, title_from_prompt};
use forge_core::{NewEvent, Project, ProjectId, SessionId, Topic, now_ms};
use forge_engines::acp::AcpBackend;
use forge_engines::backend::{
    AcpTurn, BoxFuture, Effort, EngineBackend, McpAttach, McpMode, TimeoutPolicy, Turn,
    TurnControl, TurnRequest,
};
use forge_engines::cli_backend::CliBackend;
use forge_engines::detect::{CliDetector, DetectedCli};
use forge_engines::error::EngineError;
use forge_engines::models::model_choices;
use forge_engines::registry::CliRegistry;
use forge_git::{CheckpointRef, Checkpointer, GitError};
use forge_paths::fence::ProcessFence;
use forge_paths::project::ProjectDirs;
use forge_paths::{DataDir, PathsError};
use forge_store::{Store, StoreError};
use tokio::sync::{Mutex, mpsc, watch};

use crate::BusyCounter;
use crate::acp_agents::{AcpAgents, AgentError, AgentLookup};
use crate::hub::{EventHub, blocking};

const DELTA_WINDOW: Duration = Duration::from_millis(100);
const DELTA_CAP_BYTES: usize = 8 * 1024;
const SHUTDOWN_WAIT: Duration = Duration::from_secs(6);
const TURN_TAIL_WAIT: Duration = Duration::from_secs(2);

/// Errors from the turn service. The IPC shell maps these to wire error codes.
#[derive(Debug, thiserror::Error)]
pub enum TurnError {
    /// The session or its project work tree is busy.
    #[error("{0}")]
    SessionBusy(&'static str),
    #[error("session does not exist")]
    NoSuchSession,
    #[error("engine is not installed or configured")]
    NoEngine,
    /// The pair recipe's lead engine is not installed or configured.
    #[error("pair lead engine {0:?} is not installed or configured")]
    PairLeadNoEngine(EngineKind),
    #[error("bad input: {0}")]
    BadInput(String),
    #[error("store: {0}")]
    Store(#[from] StoreError),
    #[error("engine driver: {0}")]
    Driver(#[from] TurnDriverError),
    #[error("git: {0}")]
    Git(#[from] GitError),
}

/// Errors from the production engine driver.
#[derive(Debug, thiserror::Error)]
pub enum TurnDriverError {
    #[error("engine is not installed or configured")]
    NoEngine,
    #[error("paths: {0}")]
    Paths(#[from] PathsError),
    #[error("engine: {0}")]
    Engine(#[from] EngineError),
    #[error("{0}")]
    Agent(#[from] AgentError),
}

/// The interrupt half of a running engine turn.
pub trait TurnInterrupt: Send + Sync {
    /// Ask the turn to stop. Implementations are idempotent.
    fn interrupt(&self);
}

/// A started turn in the shape the daemon needs: ordered events plus an interrupt handle.
pub struct DrivenTurn {
    /// Engine events. Exactly one terminal `Exited` is expected from the backend.
    pub events: mpsc::Receiver<EngineEvent>,
    pub interrupt: Arc<dyn TurnInterrupt>,
}

/// Engine inventory and launch surface used by `TurnService`. Tests replace it with a
/// fake driver; production uses installed CLIs.
pub trait TurnDriver: fmt::Debug + Send + Sync {
    fn engines<'a>(&'a self) -> BoxFuture<'a, Vec<EngineInfo>>;
    fn start_turn<'a>(
        &'a self,
        project: &'a Path,
        engine: EngineKind,
        req: TurnRequest,
    ) -> BoxFuture<'a, Result<DrivenTurn, TurnDriverError>>;

    /// Start one turn with an already built process fence. Drivers that do not care about
    /// fences may use the default, which behaves exactly like [`TurnDriver::start_turn`].
    fn start_turn_fenced<'a>(
        &'a self,
        project: &'a Path,
        engine: EngineKind,
        req: TurnRequest,
        fence: Option<&'a ProcessFence>,
    ) -> BoxFuture<'a, Result<DrivenTurn, TurnDriverError>> {
        let _ = fence;
        self.start_turn(project, engine, req)
    }

    fn read_agent_options<'a>(
        &'a self,
        agent: &'a AgentId,
        cwd: Option<&'a Path>,
    ) -> BoxFuture<'a, Result<(), TurnDriverError>> {
        let _ = (agent, cwd);
        Box::pin(async { Err(TurnDriverError::NoEngine) })
    }

    fn add_agent<'a>(&'a self, agent: UserAgent) -> BoxFuture<'a, Result<(), TurnDriverError>> {
        let _ = agent;
        Box::pin(async { Err(TurnDriverError::NoEngine) })
    }

    fn remove_agent<'a>(
        &'a self,
        agent: &'a AgentId,
    ) -> BoxFuture<'a, Result<(), TurnDriverError>> {
        let _ = agent;
        Box::pin(async { Err(TurnDriverError::NoEngine) })
    }
}

struct ControlInterrupt(TurnControl);

impl TurnInterrupt for ControlInterrupt {
    fn interrupt(&self) {
        self.0.interrupt();
    }
}

#[derive(Debug, Clone)]
struct Detection {
    found: std::collections::BTreeMap<EngineKind, DetectedCli>,
    infos: Vec<EngineInfo>,
}

/// Production driver over detected engine CLIs. Detection is lazy so starting the daemon
/// never probes every CLI before the first agentic request.
#[derive(Debug)]
pub struct CliTurnDriver {
    data: DataDir,
    detection: Mutex<Option<Detection>>,
    path: Option<(OsString, OsString)>,
    acp: AcpAgents,
}

impl CliTurnDriver {
    pub fn new(data: DataDir, store: Arc<dyn Store>) -> Self {
        Self::with_lookup(data, store, AgentLookup::default())
    }

    pub fn with_lookup(data: DataDir, store: Arc<dyn Store>, lookup: AgentLookup) -> Self {
        CliTurnDriver {
            path: lookup.path.clone(),
            acp: AcpAgents::new(data.clone(), store, lookup),
            data,
            detection: Mutex::new(None),
        }
    }

    pub fn acp_agents(&self) -> &AcpAgents {
        &self.acp
    }

    async fn detection(&self) -> Result<Detection, TurnDriverError> {
        let mut guard = self.detection.lock().await;
        if let Some(detection) = guard.as_ref() {
            return Ok(detection.clone());
        }
        let fence = ProcessFence::for_data(&self.data)?;
        let registry = CliRegistry::builtin();
        let mut detector = CliDetector::new(fence);
        if let Some((path, pathext)) = &self.path {
            detector = detector.with_lookup(path.clone(), pathext.clone());
        }
        let report = detector.detect_all(&registry).await;
        let infos = registry
            .kinds()
            .filter_map(|kind| {
                let spec = registry.spec(kind)?;
                let detected = report.found.get(&kind);
                Some(EngineInfo {
                    kind,
                    command: spec.command.to_owned(),
                    installed: detected.is_some(),
                    version: detected.map(|d| d.version.clone()),
                    capabilities: spec.capabilities,
                    models: Vec::new(),
                    models_source: None,
                    model_choices: model_choices(kind),
                    acp: None,
                })
            })
            .collect();
        let detection = Detection {
            found: report.found,
            infos,
        };
        *guard = Some(detection.clone());
        Ok(detection)
    }
}

impl TurnDriver for CliTurnDriver {
    fn engines<'a>(&'a self) -> BoxFuture<'a, Vec<EngineInfo>> {
        Box::pin(async move {
            let mut infos = self
                .detection()
                .await
                .map(|detection| detection.infos)
                .unwrap_or_default();
            crate::model_lists::fill(
                &mut infos,
                &self.data,
                forge_paths::engine_homes::codex_models_cache(),
            )
            .await;
            infos.extend(self.acp.rows().await);
            infos
        })
    }

    fn start_turn<'a>(
        &'a self,
        project: &'a Path,
        engine: EngineKind,
        req: TurnRequest,
    ) -> BoxFuture<'a, Result<DrivenTurn, TurnDriverError>> {
        self.start_turn_fenced(project, engine, req, None)
    }

    fn start_turn_fenced<'a>(
        &'a self,
        project: &'a Path,
        engine: EngineKind,
        req: TurnRequest,
        fence: Option<&'a ProcessFence>,
    ) -> BoxFuture<'a, Result<DrivenTurn, TurnDriverError>> {
        Box::pin(async move {
            let fence = match fence {
                Some(fence) => fence.clone(),
                None => {
                    let dirs = ProjectDirs::open(project)?;
                    ProcessFence::for_project(&dirs)?
                }
            };
            let mut turn: Turn = if engine == EngineKind::Acp {
                let agent = req
                    .acp
                    .as_ref()
                    .map(|acp| acp.agent.clone())
                    .ok_or(TurnDriverError::NoEngine)?;
                let launch = self
                    .acp
                    .launch(&agent)
                    .await?
                    .ok_or(TurnDriverError::NoEngine)?;
                let backend =
                    AcpBackend::new(launch, fence, project.to_path_buf(), self.acp.sink());
                backend.start_turn(req).await?
            } else {
                let detection = self.detection().await?;
                let detected = detection
                    .found
                    .get(&engine)
                    .cloned()
                    .ok_or(TurnDriverError::NoEngine)?;
                let backend = CliBackend::new(detected, fence)?;
                backend.start_turn(req).await?
            };
            let interrupt: Arc<dyn TurnInterrupt> = Arc::new(ControlInterrupt(turn.control()));
            let (tx, rx) = mpsc::channel(1024);
            tokio::spawn(async move {
                while let Some(event) = turn.next_event().await {
                    if tx.send(event).await.is_err() {
                        break;
                    }
                }
            });
            Ok(DrivenTurn {
                events: rx,
                interrupt,
            })
        })
    }

    fn read_agent_options<'a>(
        &'a self,
        agent: &'a AgentId,
        cwd: Option<&'a Path>,
    ) -> BoxFuture<'a, Result<(), TurnDriverError>> {
        Box::pin(async move { Ok(self.acp.read_options(agent, cwd).await?) })
    }

    fn add_agent<'a>(&'a self, agent: UserAgent) -> BoxFuture<'a, Result<(), TurnDriverError>> {
        Box::pin(async move {
            self.acp.add_user(agent).await?;
            Ok(())
        })
    }

    fn remove_agent<'a>(
        &'a self,
        agent: &'a AgentId,
    ) -> BoxFuture<'a, Result<(), TurnDriverError>> {
        Box::pin(async move { Ok(self.acp.remove_user(agent).await?) })
    }
}

enum RunningState {
    Claimed {
        project: ProjectId,
        counts_project: bool,
        rewind_claim: bool,
    },
    Running {
        project: ProjectId,
        turn: TurnId,
        interrupt: Arc<dyn TurnInterrupt>,
    },
}

impl RunningState {
    fn project(&self) -> ProjectId {
        match self {
            RunningState::Claimed { project, .. } | RunningState::Running { project, .. } => {
                *project
            }
        }
    }

    fn counts_project(&self) -> bool {
        match self {
            RunningState::Claimed { counts_project, .. } => *counts_project,
            RunningState::Running { .. } => true,
        }
    }
}

#[derive(Default)]
struct TurnsState {
    running: HashMap<SessionId, RunningState>,
    project_turns: HashMap<ProjectId, usize>,
    rewinding_projects: HashSet<ProjectId>,
}

impl TurnsState {
    fn remove_session(&mut self, session: SessionId) {
        let Some(state) = self.running.remove(&session) else {
            return;
        };
        if state.counts_project()
            && let Some(count) = self.project_turns.get_mut(&state.project())
        {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.project_turns.remove(&state.project());
            }
        }
        let rewind_claim = matches!(
            &state,
            RunningState::Claimed {
                rewind_claim: true,
                ..
            }
        );
        if rewind_claim {
            self.rewinding_projects.remove(&state.project());
        }
    }
}

/// Static parts needed to attach Forge's per-turn MCP server to a pair lead Build turn.
#[derive(Debug, Clone)]
pub struct LeadMcp {
    pub exe: PathBuf,
    pub data_dir: PathBuf,
    pub max_wait_s: u32,
}

struct Inner {
    store: Arc<dyn Store>,
    hub: Arc<EventHub>,
    driver: Arc<dyn TurnDriver>,
    checkpointer: Checkpointer,
    busy: BusyCounter,
    state: Mutex<TurnsState>,
    ended: watch::Sender<u64>,
    session_ended: tokio::sync::broadcast::Sender<SessionId>,
    caps: Arc<crate::hydra_wire::McpCaps>,
    lead_mcp: std::sync::Mutex<Option<LeadMcp>>,
    ui_access_env: std::sync::Mutex<(Option<String>, Option<PathBuf>)>,
}

/// Daemon-owned agentic operations. The session map is the single serialized write owner
/// for the "one running turn per session" invariant; unrelated sessions proceed independently.
#[derive(Clone)]
pub struct TurnService {
    inner: Arc<Inner>,
}

impl TurnService {
    pub fn new(
        store: Arc<dyn Store>,
        hub: Arc<EventHub>,
        driver: Arc<dyn TurnDriver>,
        checkpointer: Checkpointer,
        busy: BusyCounter,
    ) -> Self {
        let (ended, _) = watch::channel(0_u64);
        TurnService {
            inner: Arc::new(Inner {
                store,
                hub,
                driver,
                checkpointer,
                busy,
                state: Mutex::new(TurnsState::default()),
                ended,
                session_ended: tokio::sync::broadcast::channel(64).0,
                caps: Arc::new(crate::hydra_wire::McpCaps::default()),
                lead_mcp: std::sync::Mutex::new(None),
                ui_access_env: std::sync::Mutex::new((None, None)),
            }),
        }
    }

    /// A counter bumped whenever a turn's terminal bookkeeping finishes.
    pub fn turn_endings(&self) -> watch::Receiver<u64> {
        self.inner.ended.subscribe()
    }

    pub fn session_turn_endings(&self) -> tokio::sync::broadcast::Receiver<SessionId> {
        self.inner.session_ended.subscribe()
    }

    pub async fn session_running(&self, session: SessionId) -> bool {
        self.inner.state.lock().await.running.contains_key(&session)
    }

    /// The in-memory Hydra capability registry used by IPC dispatch.
    pub fn head_caps(&self) -> Arc<crate::hydra_wire::McpCaps> {
        Arc::clone(&self.inner.caps)
    }

    /// Configure MCP attachment for subsequent pair lead Build turns.
    pub fn configure_lead_mcp(&self, config: LeadMcp) {
        *self
            .inner
            .lead_mcp
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(config);
    }

    pub fn configure_ui_access_env(&self, env: Option<String>, forge_root: Option<PathBuf>) {
        *self
            .inner
            .ui_access_env
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = (env, forge_root);
    }

    fn ui_access(&self, mode: AgentMode, is_head: bool, project_root: &Path) -> UiAccess {
        let (env, forge_root) = self
            .inner
            .ui_access_env
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        if !crate::ui_wire::is_forge_project(forge_root.as_deref(), project_root) {
            return UiAccess::None;
        }
        match crate::ui_wire::ui_access_for(crate::ui_wire::dev_build(), env.as_deref(), is_head) {
            UiAccess::Drive if mode != AgentMode::Build => UiAccess::Read,
            access => access,
        }
    }

    /// Close rows left open by a daemon that exited before terminal bookkeeping ran.
    pub async fn close_open_turns(&self) -> Result<(), StoreError> {
        let open = blocking(&self.inner.store, |s| s.open_turns()).await?;
        for row in open {
            let turn = row.id;
            let session = row.session;
            let completion = TurnCompletion {
                outcome: TurnEnd::Interrupted,
                usage: TokenUsage::default(),
                resume_token: row.resume_token.clone(),
                checkpoint_ref: row.checkpoint_ref.clone(),
                ended_ms: now_ms(),
            };
            blocking(&self.inner.store, move |s| s.end_turn(turn, &completion)).await?;
            self.inner
                .hub
                .publish(NewEvent {
                    topic: Topic::session(session),
                    kind: "turn.notice".to_owned(),
                    payload: serde_json::json!({
                        "message": "Forge was closed during this turn"
                    }),
                })
                .await?;
            self.inner
                .hub
                .publish(
                    AgentEvent::TurnEnded {
                        turn,
                        end: TurnEnd::Interrupted,
                        usage: TokenUsage::default(),
                    }
                    .to_new_event(session),
                )
                .await?;
            if let Ok(row) = blocking(&self.inner.store, move |s| s.session_row(session)).await {
                self.inner
                    .hub
                    .publish(AgentEvent::SessionUpdated(row).to_new_event(session))
                    .await?;
            }
        }
        Ok(())
    }

    /// Open or create a project and report its git branch when the root itself is a work tree.
    pub async fn open_project(
        &self,
        root: PathBuf,
    ) -> Result<(Project, Option<String>), TurnError> {
        let dirs = ProjectDirs::open(&root).map_err(|err| TurnError::BadInput(err.to_string()))?;
        let root = dirs.root().to_path_buf();
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| root.to_string_lossy().into_owned());
        let store_root = root.clone();
        let project = blocking(&self.inner.store, move |s| {
            s.upsert_project(&store_root, &name)
        })
        .await?;
        let branch = self.inner.checkpointer.branch(&root).await;
        Ok((project, branch))
    }

    pub async fn list_sessions(&self, project: ProjectId) -> Result<Vec<SessionRow>, TurnError> {
        blocking(&self.inner.store, move |s| s.session_rows(project))
            .await
            .map_err(Into::into)
    }

    /// Create a session and publish its sidebar row.
    pub async fn create_session(&self, project: ProjectId) -> Result<SessionRow, TurnError> {
        let session = blocking(&self.inner.store, move |s| {
            s.create_session(project, DEFAULT_SESSION_TITLE)
        })
        .await?;
        let id = session.id;
        let row = blocking(&self.inner.store, move |s| s.session_row(id)).await?;
        self.publish_agent(AgentEvent::SessionUpdated(row.clone()), id)
            .await?;
        Ok(row)
    }

    /// Update title or settings and publish the new row.
    pub async fn update_session(
        &self,
        session: SessionId,
        patch: SessionPatch,
    ) -> Result<SessionRow, TurnError> {
        if let Some(settings) = &patch.settings {
            validate_acp(settings.engine, settings.agent())?;
        }
        let row = blocking(&self.inner.store, move |s| {
            s.update_session(session, &patch)
        })
        .await
        .map_err(|err| match err {
            StoreError::NotFound("session") => TurnError::NoSuchSession,
            other => TurnError::Store(other),
        })?;
        self.publish_agent(AgentEvent::SessionUpdated(row.clone()), session)
            .await?;
        Ok(row)
    }

    async fn title_from_first_prompt(&self, session: SessionId, prompt: &str) {
        let Some(title) = title_from_prompt(prompt) else {
            return;
        };
        let patch = SessionPatch {
            title: Some(title),
            settings: None,
        };
        if let Err(err) = self.update_session(session, patch).await {
            tracing::warn!(%err, "session title could not be set from the first prompt");
        }
    }

    /// Delete a session, its rows and its checkpoint refs. Refused while a turn runs.
    pub async fn delete_session(&self, session: SessionId) -> Result<(), TurnError> {
        let row = self.session_row(session).await?;
        {
            let mut state = self.inner.state.lock().await;
            if state.running.contains_key(&session) {
                return Err(TurnError::SessionBusy("session already has a running turn"));
            }
            state.running.insert(
                session,
                RunningState::Claimed {
                    project: row.session.project,
                    counts_project: false,
                    rewind_claim: false,
                },
            );
        }
        let cleanup = ClaimCleanup {
            service: self.clone(),
            session,
        };
        let root = match self.project_root(row.session.project).await {
            Ok(root) => root,
            Err(err) => return Err(self.finish_claim_error(cleanup, err).await),
        };
        if let Err(err) = self
            .inner
            .checkpointer
            .delete_session_refs(&root, session)
            .await
        {
            return Err(self.finish_claim_error(cleanup, err).await);
        }
        if let Err(err) = blocking(&self.inner.store, move |s| s.delete_session(session)).await {
            return Err(self.finish_claim_error(cleanup, err).await);
        }
        cleanup.finish().await;
        Ok(())
    }

    pub async fn engines(&self) -> Vec<EngineInfo> {
        self.inner.driver.engines().await
    }

    pub async fn read_agent_options(
        &self,
        agent: AgentId,
        project: Option<ProjectId>,
    ) -> Result<(), TurnError> {
        let root = match project {
            Some(project) => Some(self.project_root(project).await?),
            None => None,
        };
        self.inner
            .driver
            .read_agent_options(&agent, root.as_deref())
            .await?;
        Ok(())
    }

    pub async fn add_agent(&self, agent: UserAgent) -> Result<(), TurnError> {
        self.inner.driver.add_agent(agent).await?;
        Ok(())
    }

    pub async fn remove_agent(&self, agent: AgentId) -> Result<(), TurnError> {
        self.inner.driver.remove_agent(&agent).await?;
        Ok(())
    }

    /// Start a turn and return its row id once the engine process or exchange has started.
    pub async fn start_turn(&self, start: StartTurn) -> Result<TurnId, TurnError> {
        let row = self.session_row(start.session).await?;
        let project_root = self.project_root(row.session.project).await?;
        self.start_turn_placed(start, project_root.clone(), project_root, None, false)
            .await
    }

    /// Start a daemon-owned turn at an explicit working tree. Editing heads pass their own
    /// slug so the engine process receives the per-head fence; ordinary turns use `start_turn`.
    pub async fn start_turn_in(
        &self,
        start: StartTurn,
        project_root: PathBuf,
        cwd: PathBuf,
        fence_slug: Option<&HeadSlug>,
    ) -> Result<TurnId, TurnError> {
        self.start_turn_placed(start, project_root, cwd, fence_slug, true)
            .await
    }

    async fn start_turn_placed(
        &self,
        start: StartTurn,
        project_root: PathBuf,
        cwd: PathBuf,
        fence_slug: Option<&HeadSlug>,
        is_head: bool,
    ) -> Result<TurnId, TurnError> {
        let row = self.session_row(start.session).await?;
        validate_attachments(&project_root, &start.attachments)?;
        let pair = row.settings.pair.as_ref().and_then(|id| builtin_recipe(id));
        let mut start = start;
        if pair.is_some() {
            let spec = row.settings.effective_engine_spec();
            start.engine = spec.engine;
            start.model = spec.model;
            start.effort = spec.effort;
            if start.agent() != spec.agent.as_ref() {
                start.acp = spec.agent.map(AcpSelection::new);
            }
        }
        validate_acp(start.engine, start.agent())?;
        let engine_name = self
            .inner
            .driver
            .engines()
            .await
            .into_iter()
            .find(|engine| engine.is(start.engine, start.agent()) && engine.installed)
            .map(|engine| match engine.acp {
                Some(acp) => acp.name,
                None => format!("{:?}", engine.kind),
            });
        let Some(engine_name) = engine_name else {
            return Err(if pair.is_some() {
                TurnError::PairLeadNoEngine(start.engine)
            } else {
                TurnError::NoEngine
            });
        };

        let turns = blocking(&self.inner.store, move |s| s.turns(start.session)).await?;
        let first_turn = turns.is_empty();
        let engine_switched = turns.last().is_some_and(|last| {
            last.engine != start.engine || last.agent.as_ref() != start.agent()
        });
        let policy = forge_engines::modes::resolve(
            start.mode,
            start.engine,
            start.model.clone(),
            row.settings.ask_model.clone(),
        );
        let mut prompt = start.prompt.clone();
        if !policy.prompt_prefix.is_empty() {
            prompt = format!("{}\n\n{prompt}", policy.prompt_prefix);
        }
        let rewind_note = self.read_rewind_note(start.session).await?;
        if let Some(checkpoint) = rewind_note {
            prompt =
                format!("forge note: files were rewound to checkpoint {checkpoint}.\n\n{prompt}");
        }
        if let Some(pair) = pair {
            let notices = blocking(&self.inner.store, move |s| {
                s.undelivered_notices(start.session)
            })
            .await?;
            if !notices.is_empty() {
                let ids: Vec<_> = notices.iter().map(|notice| notice.id).collect();
                blocking(&self.inner.store, move |s| s.mark_delivered(&ids, now_ms())).await?;
                let text = notices
                    .iter()
                    .map(|notice| format!("- {}", notice.text))
                    .collect::<Vec<_>>()
                    .join("\n");
                prompt = format!("Hydra head notices:\n{text}\n\n{prompt}");
            }
            if start.mode == AgentMode::Build {
                prompt = format!("{}\n\n{prompt}", forge_hydra::lead_prefix(pair));
            }
        }
        let is_acp = start.engine == EngineKind::Acp;
        let requested_effort = start
            .effort
            .as_ref()
            .filter(|_| !is_acp)
            .map(|level| {
                effort(level.as_str()).ok_or_else(|| {
                    TurnError::BadInput(format!("unknown effort level {}", level.as_str()))
                })
            })
            .transpose()?;
        let agent = start.agent().cloned();
        let resume = blocking(&self.inner.store, move |s| {
            s.last_resume_token(start.session, start.engine, agent.as_ref())
        })
        .await?;

        let mut session_ended = self.inner.session_ended.subscribe();
        let mut waited_for_tail = false;
        loop {
            let running_turn = {
                let state = self.inner.state.lock().await;
                match state.running.get(&start.session) {
                    Some(RunningState::Running { turn, .. }) => Some(*turn),
                    Some(RunningState::Claimed { .. }) => {
                        return Err(TurnError::SessionBusy("session already has a running turn"));
                    }
                    None => None,
                }
            };
            let Some(turn) = running_turn else { break };
            let session = start.session;
            let ending = blocking(&self.inner.store, move |s| s.turns(session))
                .await?
                .iter()
                .any(|row| row.id == turn && row.ended_ms.is_some());
            if !ending || waited_for_tail {
                return Err(TurnError::SessionBusy("session already has a running turn"));
            }
            waited_for_tail = true;
            let _ = tokio::time::timeout(TURN_TAIL_WAIT, async {
                loop {
                    match session_ended.recv().await {
                        Ok(ended) if ended != session => {}
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        _ => break,
                    }
                }
            })
            .await;
        }
        {
            let mut state = self.inner.state.lock().await;
            if state.running.contains_key(&start.session) {
                return Err(TurnError::SessionBusy("session already has a running turn"));
            }
            if state.rewinding_projects.contains(&row.session.project) {
                return Err(TurnError::SessionBusy(
                    "project files are being rewound; try again when it finishes",
                ));
            }
            *state.project_turns.entry(row.session.project).or_insert(0) += 1;
            state.running.insert(
                start.session,
                RunningState::Claimed {
                    project: row.session.project,
                    counts_project: true,
                    rewind_claim: false,
                },
            );
        }
        let cleanup_claim = ClaimCleanup {
            service: self.clone(),
            session: start.session,
        };

        let guard = self.inner.busy.guard();
        if first_turn {
            let tracked = match self
                .inner
                .checkpointer
                .snapshot(&project_root, start.session, 0)
                .await
            {
                Ok(checkpoint) => checkpoint.is_some(),
                Err(err) => {
                    tracing::warn!(%err, "initial checkpoint failed");
                    false
                }
            };
            if let Err(err) = self
                .publish_agent(
                    AgentEvent::CheckpointCreated { n: 0, tracked },
                    start.session,
                )
                .await
            {
                tracing::warn!(%err, "initial checkpoint event could not be published");
            }
        }

        let pair_lead_build = pair.is_some() && start.mode == AgentMode::Build;
        let browser_access = match start.mode {
            AgentMode::Build => BrowserAccess::Full,
            AgentMode::Plan | AgentMode::Ask => BrowserAccess::ReadOnly,
        };
        let scope = if pair_lead_build {
            McpScope::heads_and_index()
        } else {
            McpScope::index_only()
        }
        .with_browser(browser_access)
        .with_build(start.mode == AgentMode::Build)
        .with_ui(self.ui_access(start.mode, is_head, &project_root));
        let engine_mcp = if is_acp {
            McpMode::AcpSession
        } else {
            CliRegistry::builtin()
                .spec(start.engine)
                .map(|spec| spec.mcp)
                .unwrap_or(McpMode::Unsupported)
        };
        let lead_mcp = self
            .inner
            .lead_mcp
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .filter(|_| engine_mcp != McpMode::Unsupported || pair_lead_build);
        let lead_cap = lead_mcp
            .is_some()
            .then(|| self.inner.caps.mint(start.session, scope));
        let mcp = lead_cap
            .clone()
            .zip(lead_mcp)
            .map(|(cap, config)| McpAttach {
                exe: config.exe,
                data_dir: config.data_dir,
                cap,
                scope,
                max_wait_s: config.max_wait_s,
            });
        let prompt = if mcp.is_some() {
            let project_id = row.session.project;
            let project_name = blocking(&self.inner.store, move |s| {
                s.projects().map(|projects| {
                    projects
                        .into_iter()
                        .find(|p| p.id == project_id)
                        .map(|p| p.name)
                })
            })
            .await?
            .unwrap_or_default();
            let engine_label = match policy.model.as_ref() {
                Some(model) => format!("{} {}", engine_name.to_lowercase(), model.as_str()),
                None => engine_name.to_lowercase(),
            };
            let primer = forge_core::surface::primer(&forge_core::surface::PrimerFacts {
                project: &project_name,
                project_id,
                session: start.session,
                mode: start.mode,
                engine: &engine_label,
                context_tokens: turns.last().and_then(|last| last.input_tokens),
            });
            format!(
                "{primer}

{prompt}"
            )
        } else {
            prompt
        };
        let request = TurnRequest {
            prompt,
            model: policy.model.as_ref().map(|m| m.as_str().to_owned()),
            resume,
            mode: policy.turn_mode,
            effort: requested_effort,
            mcp,
            timeouts: row
                .settings
                .idle_timeout_s
                .map(|idle| TimeoutPolicy {
                    idle: Duration::from_secs(u64::from(idle)),
                    ..TimeoutPolicy::default()
                })
                .unwrap_or_default(),
            acp: start.acp.as_ref().map(|acp| AcpTurn {
                agent: acp.agent.clone(),
                model: policy.model.as_ref().map(|m| m.as_str().to_owned()),
                effort: start.effort.as_ref().map(|e| e.as_str().to_owned()),
                options: acp.options.clone(),
                forge_mode: start.mode,
            }),
        };
        let fence = match fence_slug {
            Some(slug) => {
                let dirs = ProjectDirs::open(&project_root)
                    .map_err(|err| TurnError::BadInput(err.to_string()))?;
                Some(
                    ProcessFence::for_head(&dirs, slug.as_str())
                        .map_err(|err| TurnError::BadInput(err.to_string()))?,
                )
            }
            None => None,
        };
        let driven = match self
            .inner
            .driver
            .start_turn_fenced(&cwd, start.engine, request, fence.as_ref())
            .await
        {
            Ok(turn) => turn,
            Err(err) => {
                if let Some(cap) = &lead_cap {
                    self.inner.caps.revoke_cap(cap);
                }
                drop(guard);
                return Err(self.finish_claim_error(cleanup_claim, err).await);
            }
        };

        let mut stored_start = start.clone();
        stored_start.model = policy.model.clone();
        let started_ms = now_ms();
        let turn_row = match blocking(&self.inner.store, move |s| {
            s.begin_turn(&stored_start, started_ms)
        })
        .await
        {
            Ok(row) => row,
            Err(err) => {
                if let Some(cap) = &lead_cap {
                    self.inner.caps.revoke_cap(cap);
                }
                driven.interrupt.interrupt();
                drop(guard);
                return Err(self.finish_claim_error(cleanup_claim, err).await);
            }
        };
        if let Some(cap) = &lead_cap {
            self.inner.caps.attach(cap, turn_row.id);
        }

        {
            let mut state = self.inner.state.lock().await;
            state.running.insert(
                start.session,
                RunningState::Running {
                    project: row.session.project,
                    turn: turn_row.id,
                    interrupt: Arc::clone(&driven.interrupt),
                },
            );
        }
        if rewind_note.is_some() {
            let key = rewind_key(start.session);
            if let Err(err) = blocking(&self.inner.store, move |s| s.kv_set(&key, "")).await {
                tracing::warn!(%err, "rewind note could not be cleared");
            }
        }

        if engine_switched
            && let Err(err) = self
                .publish_notice(
                    start.session,
                    format!(
                        "engine switched to {engine_name}; this engine starts without the previous engine's memory"
                    ),
                )
                .await
        {
            tracing::warn!(%err, "engine switch notice could not be published");
        }
        if let Err(err) = self
            .publish_agent(
                AgentEvent::TurnStarted {
                    turn: turn_row.id,
                    n: turn_row.n,
                    mode: start.mode,
                    engine: start.engine,
                    model: policy.model,
                    effort: start.effort.clone(),
                    prompt: start.prompt.clone(),
                    attachments: start.attachments.clone(),
                    approves_plan: start.approves_plan,
                    agent: start.agent().cloned(),
                },
                start.session,
            )
            .await
        {
            tracing::warn!(%err, "turn start event could not be published");
        }
        if first_turn && row.session.title == DEFAULT_SESSION_TITLE {
            self.title_from_first_prompt(start.session, &start.prompt)
                .await;
        }

        let turn_id = turn_row.id;
        cleanup_claim.disarm();
        tokio::spawn(self.clone().run_turn(TurnRun {
            row: turn_row,
            project_root,
            events: driven.events,
            busy: guard,
        }));
        Ok(turn_id)
    }

    async fn finish_claim_error<E: Into<TurnError>>(
        &self,
        cleanup: ClaimCleanup,
        err: E,
    ) -> TurnError {
        cleanup.finish().await;
        err.into()
    }

    /// Interrupt a running turn. Repeating it or interrupting after completion is a no-op.
    pub async fn interrupt_turn(&self, turn: TurnId) {
        let control = {
            let state = self.inner.state.lock().await;
            state.running.values().find_map(|state| match state {
                RunningState::Running {
                    turn: id,
                    interrupt,
                    ..
                } if *id == turn => Some(Arc::clone(interrupt)),
                _ => None,
            })
        };
        if let Some(control) = control {
            control.interrupt();
        }
    }

    /// Interrupt every running turn and wait briefly for their terminal bookkeeping.
    pub async fn shutdown(&self) {
        let mut interrupted = std::collections::HashSet::new();
        let started = Instant::now();
        while started.elapsed() < SHUTDOWN_WAIT {
            let controls: Vec<(TurnId, Arc<dyn TurnInterrupt>)> = {
                let state = self.inner.state.lock().await;
                if state.running.is_empty() {
                    return;
                }
                state
                    .running
                    .values()
                    .filter_map(|state| match state {
                        RunningState::Running {
                            turn, interrupt, ..
                        } if !interrupted.contains(turn) => Some((*turn, Arc::clone(interrupt))),
                        _ => None,
                    })
                    .collect()
            };
            for (turn, control) in controls {
                interrupted.insert(turn);
                control.interrupt();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tracing::warn!("daemon shutdown finished with turns still marked running");
    }

    /// Rewind files to a checkpoint. The engine conversation itself is not rewound; the
    /// next prompt gets the one-line file rewind note recorded here.
    pub async fn rewind(&self, session: SessionId, checkpoint: u32) -> Result<(), TurnError> {
        let row = self.session_row(session).await?;
        {
            let mut state = self.inner.state.lock().await;
            if state.running.contains_key(&session) {
                return Err(TurnError::SessionBusy("session already has a running turn"));
            }
            if state.project_turns.contains_key(&row.session.project) {
                return Err(TurnError::SessionBusy(
                    "another session in this project has a running turn",
                ));
            }
            if state.rewinding_projects.contains(&row.session.project) {
                return Err(TurnError::SessionBusy(
                    "project files are already being rewound",
                ));
            }
            state.rewinding_projects.insert(row.session.project);
            state.running.insert(
                session,
                RunningState::Claimed {
                    project: row.session.project,
                    counts_project: false,
                    rewind_claim: true,
                },
            );
        }
        let cleanup = ClaimCleanup {
            service: self.clone(),
            session,
        };
        let guard = self.inner.busy.guard();
        let result = self.rewind_claimed(&row, checkpoint).await;
        drop(guard);
        cleanup.finish().await;
        result
    }

    async fn rewind_claimed(&self, row: &SessionRow, checkpoint: u32) -> Result<(), TurnError> {
        let session = row.session.id;
        let root = self.project_root(row.session.project).await?;
        let restored = self
            .inner
            .checkpointer
            .restore(&root, &CheckpointRef::new(session, checkpoint))
            .await?;
        let key = rewind_key(session);
        blocking(&self.inner.store, move |s| {
            s.kv_set(&key, &checkpoint.to_string())
        })
        .await?;
        self.publish_agent(
            AgentEvent::SessionRewound {
                to: checkpoint,
                restored: restored.restored,
            },
            session,
        )
        .await?;
        if let Ok(row) = self.session_row(session).await {
            self.publish_agent(AgentEvent::SessionUpdated(row), session)
                .await?;
        }
        Ok(())
    }

    async fn session_row(&self, session: SessionId) -> Result<SessionRow, TurnError> {
        blocking(&self.inner.store, move |s| s.session_row(session))
            .await
            .map_err(|err| match err {
                StoreError::NotFound("session") => TurnError::NoSuchSession,
                other => TurnError::Store(other),
            })
    }

    pub async fn project_root(&self, project: ProjectId) -> Result<PathBuf, TurnError> {
        let root = blocking(&self.inner.store, move |s| {
            s.projects().and_then(|projects| {
                projects
                    .into_iter()
                    .find(|p| p.id == project)
                    .map(|p| p.root)
                    .ok_or(StoreError::NotFound("project"))
            })
        })
        .await?;
        Ok(root)
    }

    /// Whether any running turn or rewind currently owns writes in this project's work tree.
    pub async fn project_busy(&self, project: ProjectId) -> bool {
        let state = self.inner.state.lock().await;
        state.project_turns.contains_key(&project) || state.rewinding_projects.contains(&project)
    }

    pub async fn project_busy_except(&self, project: ProjectId, own: Option<SessionId>) -> bool {
        let state = self.inner.state.lock().await;
        state.rewinding_projects.contains(&project)
            || state.running.iter().any(|(session, running)| {
                Some(*session) != own && running.counts_project() && running.project() == project
            })
    }

    async fn read_rewind_note(&self, session: SessionId) -> Result<Option<u32>, TurnError> {
        let key = rewind_key(session);
        let read_key = key.clone();
        let value = blocking(&self.inner.store, move |s| s.kv_get(&read_key)).await?;
        let Some(value) = value else { return Ok(None) };
        if value.is_empty() {
            return Ok(None);
        }
        Ok(value.parse::<u32>().ok())
    }

    async fn publish_agent(&self, event: AgentEvent, session: SessionId) -> Result<(), TurnError> {
        self.inner.hub.publish(event.to_new_event(session)).await?;
        Ok(())
    }

    async fn publish_notice(&self, session: SessionId, message: String) -> Result<(), TurnError> {
        self.inner
            .hub
            .publish(NewEvent {
                topic: Topic::session(session),
                kind: "turn.notice".to_owned(),
                payload: serde_json::json!({ "message": message }),
            })
            .await?;
        Ok(())
    }

    async fn keep_context(
        &self,
        session: SessionId,
        turn: TurnId,
        tokens: u64,
        window: Option<u64>,
    ) {
        let kept = blocking(&self.inner.store, move |s| {
            s.set_turn_context(turn, tokens)?;
            match window {
                Some(window) => s.kv_set(
                    &crate::ledger_wire::window_key(session),
                    &window.to_string(),
                ),
                None => Ok(()),
            }
        })
        .await;
        if let Err(err) = kept {
            tracing::warn!(%err, "context size could not be kept");
        }
    }

    async fn run_turn(self, run: TurnRun) {
        let session = run.row.session;
        let mut events = run.events;
        let mut coalescer = DeltaCoalescer::new();
        let mut terminal = None;
        let mut usage = TokenUsage::default();
        let mut resume_token: Option<ResumeToken> = None;
        let acp = run.row.engine == EngineKind::Acp;
        let mut acp_cost: Option<(String, u64, Option<u64>)> = None;

        while let Some(mut event) = coalescer.next(&mut events).await {
            match &mut event {
                EngineEvent::SessionStarted {
                    resume, session_id, ..
                } => {
                    if resume.is_some() {
                        resume_token = resume.clone();
                    }
                    if acp {
                        let key = acp_cost_key(run.row.agent.as_ref(), session_id.as_str());
                        let read = key.clone();
                        let base = blocking(&self.inner.store, move |s| s.kv_get(&read))
                            .await
                            .ok()
                            .flatten()
                            .and_then(|value| value.parse::<u64>().ok())
                            .unwrap_or(0);
                        acp_cost = Some((key, base, None));
                    }
                }
                EngineEvent::Usage { usage: current } => {
                    if let Some((_, base, total)) = acp_cost.as_mut()
                        && let Some(cumulative) = current.cost_usd_micros
                    {
                        *total = Some(cumulative);
                        current.cost_usd_micros = Some(cumulative.saturating_sub(*base));
                    }
                    usage = *current;
                }
                EngineEvent::ContextUsed { tokens, window } => {
                    self.keep_context(session, run.row.id, *tokens, *window)
                        .await;
                }
                EngineEvent::Exited { outcome } => terminal = Some(*outcome),
                _ => {}
            }
            if let Err(err) = self.inner.hub.publish(event.to_new_event(session)).await {
                tracing::warn!(%err, "turn event could not be persisted");
            }
            if matches!(event, EngineEvent::Exited { .. }) {
                break;
            }
        }
        let outcome = match terminal {
            Some(outcome) => outcome,
            None => {
                let outcome = TurnEnd::Failed {
                    kind: EngineErrorKind::Internal,
                };
                let event = EngineEvent::Exited { outcome };
                if let Err(err) = self.inner.hub.publish(event.to_new_event(session)).await {
                    tracing::warn!(%err, "synthetic terminal event could not be persisted");
                }
                outcome
            }
        };
        if let Some((key, _, Some(total))) = acp_cost {
            let value = total.to_string();
            if let Err(err) = blocking(&self.inner.store, move |s| s.kv_set(&key, &value)).await {
                tracing::warn!(%err, "ACP session cost could not be kept");
            }
        }

        let checkpoint = match self
            .inner
            .checkpointer
            .snapshot(&run.project_root, session, run.row.n)
            .await
        {
            Ok(checkpoint) => checkpoint,
            Err(err) => {
                tracing::warn!(%err, "post-turn checkpoint failed");
                if let Err(err) = self
                    .publish_notice(
                        session,
                        "checkpoint could not be created; the turn still finished".to_owned(),
                    )
                    .await
                {
                    tracing::warn!(%err, "checkpoint failure notice could not be published");
                }
                None
            }
        };
        let completion = forge_core::agent::TurnCompletion {
            outcome,
            usage,
            resume_token,
            checkpoint_ref: checkpoint.as_ref().map(CheckpointRef::name),
            ended_ms: now_ms(),
        };
        let turn = run.row.id;
        let mut state = self.inner.state.lock().await;
        if let Err(err) = blocking(&self.inner.store, move |s| s.end_turn(turn, &completion)).await
        {
            tracing::warn!(%err, "turn end could not be persisted");
        }
        let row = self.session_row(session).await;
        let remove = matches!(
            state.running.get(&session),
            Some(RunningState::Running { turn: id, .. }) if *id == turn
        );
        if remove {
            state.remove_session(session);
        }
        if let Err(err) = self
            .publish_agent(
                AgentEvent::TurnEnded {
                    turn,
                    end: outcome,
                    usage,
                },
                session,
            )
            .await
        {
            tracing::warn!(%err, "turn end event could not be published");
        }
        if let Err(err) = self
            .publish_agent(
                AgentEvent::CheckpointCreated {
                    n: run.row.n,
                    tracked: checkpoint.is_some(),
                },
                session,
            )
            .await
        {
            tracing::warn!(%err, "checkpoint event could not be published");
        }
        if let Ok(row) = row
            && let Err(err) = self
                .publish_agent(AgentEvent::SessionUpdated(row), session)
                .await
        {
            tracing::warn!(%err, "session update event could not be published");
        }
        drop(state);
        self.inner.caps.revoke_turn(turn);
        let _ = self.inner.session_ended.send(session);
        self.inner
            .ended
            .send_modify(|value| *value = value.wrapping_add(1));
        drop(run.busy);
    }
}

struct TurnRun {
    row: TurnRow,
    project_root: PathBuf,
    events: mpsc::Receiver<EngineEvent>,
    busy: crate::BusyGuard,
}

struct ClaimCleanup {
    service: TurnService,
    session: SessionId,
}

impl ClaimCleanup {
    fn disarm(self) {}

    async fn finish(self) {
        let mut state = self.service.inner.state.lock().await;
        if matches!(
            state.running.get(&self.session),
            Some(RunningState::Claimed { .. })
        ) {
            state.remove_session(self.session);
        }
    }
}

fn effort(text: &str) -> Option<Effort> {
    match text.to_ascii_lowercase().as_str() {
        "low" => Some(Effort::Low),
        "medium" => Some(Effort::Medium),
        "high" => Some(Effort::High),
        "xhigh" => Some(Effort::XHigh),
        "max" => Some(Effort::Max),
        _ => None,
    }
}

fn validate_acp(engine: EngineKind, agent: Option<&AgentId>) -> Result<(), TurnError> {
    match (engine == EngineKind::Acp, agent) {
        (true, None) => Err(TurnError::BadInput("an ACP turn needs an agent".to_owned())),
        (false, Some(agent)) => Err(TurnError::BadInput(format!(
            "engine {engine:?} does not run the ACP agent {agent}"
        ))),
        _ => Ok(()),
    }
}

fn acp_cost_key(agent: Option<&AgentId>, acp_session: &str) -> String {
    let agent = agent.map(AgentId::as_str).unwrap_or_default();
    format!("acp.cost:{agent}:{acp_session}")
}

fn rewind_key(session: SessionId) -> String {
    format!("rewind-note:{}", session.0)
}

fn validate_attachments(root: &Path, attachments: &[PathBuf]) -> Result<(), TurnError> {
    if attachments.is_empty() {
        return Ok(());
    }
    let canonical_root = root
        .canonicalize()
        .map_err(|err| TurnError::BadInput(format!("project root cannot be read: {err}")))?;
    for attachment in attachments {
        let path = if attachment.is_absolute() {
            attachment.clone()
        } else {
            root.join(attachment)
        };
        let canonical = path.canonicalize().map_err(|err| {
            TurnError::BadInput(format!(
                "attachment {} cannot be read: {err}",
                attachment.display()
            ))
        })?;
        if !canonical.starts_with(&canonical_root) {
            return Err(TurnError::BadInput(format!(
                "attachment {} is outside the project",
                attachment.display()
            )));
        }
    }
    Ok(())
}

enum PendingDelta {
    Text { text: String, started: Instant },
    Thinking { text: String, started: Instant },
}

impl PendingDelta {
    fn started(&self) -> Instant {
        match self {
            PendingDelta::Text { started, .. } | PendingDelta::Thinking { started, .. } => *started,
        }
    }

    fn len(&self) -> usize {
        match self {
            PendingDelta::Text { text, .. } | PendingDelta::Thinking { text, .. } => text.len(),
        }
    }

    fn same_kind(&self, event: &EngineEvent) -> bool {
        matches!(
            (self, event),
            (PendingDelta::Text { .. }, EngineEvent::TextDelta { .. })
                | (
                    PendingDelta::Thinking { .. },
                    EngineEvent::ThinkingDelta { .. }
                )
        )
    }

    fn push(&mut self, text: &str) {
        match self {
            PendingDelta::Text { text: existing, .. }
            | PendingDelta::Thinking { text: existing, .. } => existing.push_str(text),
        }
    }

    fn into_event(self) -> EngineEvent {
        match self {
            PendingDelta::Text { text, .. } => EngineEvent::TextDelta { text },
            PendingDelta::Thinking { text, .. } => EngineEvent::ThinkingDelta { text },
        }
    }
}

/// Merges adjacent same-kind deltas for up to 100 ms or 8 KiB. Any other event flushes
/// the pending delta first, so the persisted order remains causal.
pub(crate) struct DeltaCoalescer {
    pending: Option<PendingDelta>,
    ready: VecDeque<EngineEvent>,
}

impl DeltaCoalescer {
    pub(crate) fn new() -> Self {
        DeltaCoalescer {
            pending: None,
            ready: VecDeque::new(),
        }
    }

    pub(crate) fn feed(&mut self, event: EngineEvent) {
        match event {
            EngineEvent::TextDelta { text } => self.feed_delta(text, false),
            EngineEvent::ThinkingDelta { text } => self.feed_delta(text, true),
            other => {
                self.flush_pending();
                self.ready.push_back(other);
            }
        }
    }

    fn feed_delta(&mut self, text: String, thinking: bool) {
        let event = if thinking {
            EngineEvent::ThinkingDelta { text: text.clone() }
        } else {
            EngineEvent::TextDelta { text: text.clone() }
        };
        let can_merge = self.pending.as_ref().is_some_and(|pending| {
            pending.same_kind(&event)
                && pending.started().elapsed() <= DELTA_WINDOW
                && pending.len().saturating_add(text.len()) <= DELTA_CAP_BYTES
        });
        if can_merge {
            if let Some(pending) = self.pending.as_mut() {
                pending.push(&text);
            }
            return;
        }
        self.flush_pending();
        let started = Instant::now();
        self.pending = Some(if thinking {
            PendingDelta::Thinking { text, started }
        } else {
            PendingDelta::Text { text, started }
        });
    }

    fn flush_pending(&mut self) {
        if let Some(pending) = self.pending.take() {
            self.ready.push_back(pending.into_event());
        }
    }

    #[cfg(test)]
    pub(crate) fn drain_ready(&mut self) -> Vec<EngineEvent> {
        self.ready.drain(..).collect()
    }

    pub(crate) async fn next(
        &mut self,
        events: &mut mpsc::Receiver<EngineEvent>,
    ) -> Option<EngineEvent> {
        loop {
            if let Some(event) = self.ready.pop_front() {
                return Some(event);
            }
            if let Some(pending) = self.pending.as_ref() {
                let elapsed = pending.started().elapsed();
                let wait = DELTA_WINDOW.saturating_sub(elapsed);
                if wait.is_zero() {
                    self.flush_pending();
                    continue;
                }
                match tokio::time::timeout(wait, events.recv()).await {
                    Ok(Some(event)) => self.feed(event),
                    Ok(None) => {
                        self.flush_pending();
                        return self.ready.pop_front();
                    }
                    Err(_) => self.flush_pending(),
                }
                continue;
            }
            let event = events.recv().await?;
            self.feed(event);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use forge_core::engine::EngineErrorKind;

    #[test]
    fn delta_coalescer_merges_and_flushes_before_other_events() {
        let mut coalescer = DeltaCoalescer::new();
        coalescer.feed(EngineEvent::TextDelta { text: "hel".into() });
        coalescer.feed(EngineEvent::TextDelta { text: "lo".into() });
        assert!(coalescer.drain_ready().is_empty());
        coalescer.feed(EngineEvent::Error {
            kind: EngineErrorKind::Process,
            message: "next".into(),
            recoverable: true,
        });
        let out = coalescer.drain_ready();
        assert_eq!(
            out,
            vec![
                EngineEvent::TextDelta {
                    text: "hello".into()
                },
                EngineEvent::Error {
                    kind: EngineErrorKind::Process,
                    message: "next".into(),
                    recoverable: true,
                },
            ]
        );
    }
}
