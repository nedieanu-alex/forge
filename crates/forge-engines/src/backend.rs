//! The object-safe backend trait every engine implements, and the turn handle a caller
//! drives: an event stream, a clonable control and one terminal outcome.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub use forge_core::engine::Capabilities;
use forge_core::engine::{EngineEvent, EngineKind, PlanUsage, ResumeToken, TurnEnd};
use forge_core::hydra::{McpCap, McpScope};

use crate::error::EngineError;

/// A boxed future, so the trait stays object safe without `async-trait`.
pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// An engine backend: CLI, API-key or local. Implementations produce the same [`Turn`]
/// shape regardless of transport.
pub trait EngineBackend: Send + Sync {
    /// Which engine this backend drives.
    fn kind(&self) -> EngineKind;
    /// What this backend can report or do.
    fn capabilities(&self) -> Capabilities;
    /// Start one turn. A failure here means no turn exists and no terminal event is owed.
    fn start_turn<'a>(&'a self, req: TurnRequest) -> BoxFuture<'a, Result<Turn, EngineError>>;
    /// Read plan/quota usage, when the engine exposes it. `Ok(None)` means unsupported.
    fn read_plan_usage<'a>(&'a self) -> BoxFuture<'a, Result<Option<PlanUsage>, EngineError>>;
}

/// What a turn may do. `ReadOnly` is the safe default: analysis, planning and reading
/// without edits. `Build` lets the engine change files and run commands inside its
/// documented workspace posture. Neither mode ever uses a bypass flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TurnMode {
    /// Read-only posture: claude `--permission-mode plan`, codex `sandbox_mode read-only`,
    /// opencode `--agent plan`, cursor `--mode plan`.
    #[default]
    ReadOnly,
    /// Workspace-write posture: claude `acceptEdits`, codex `workspace-write`,
    /// opencode `--agent build`, cursor agent mode.
    Build,
}

/// Reasoning effort for one turn. Which levels an engine accepts is engine-specific:
/// claude documents all five (`xhigh`/`max` measured in `claude --help`); codex takes
/// what its TOML config accepts; engines without an effort flag ignore it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effort {
    /// Low effort.
    Low,
    /// Medium effort.
    Medium,
    /// High effort.
    High,
    /// Extra high effort, where documented.
    XHigh,
    /// Maximum effort, where documented.
    Max,
}

impl Effort {
    /// The lowercase level name engines expect.
    pub fn as_str(&self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::XHigh => "xhigh",
            Effort::Max => "max",
        }
    }
}

/// How an engine CLI can receive the per-turn Forge MCP server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpMode {
    /// Claude-style inline JSON in `--mcp-config`, plus explicit tool permission.
    InlineJson,
    /// Codex-style dotted TOML configuration overrides through `-c`.
    TomlConfig,
    /// OpenCode-style inline JSON configuration in `OPENCODE_CONFIG_CONTENT`.
    EnvJson,
    /// No supported per-turn MCP mechanism; this engine cannot lead a pair.
    Unsupported,
}

/// The one Forge MCP server instance attached to an agent turn.
#[derive(Debug, Clone)]
pub struct McpAttach {
    /// The Forge executable that serves MCP.
    pub exe: PathBuf,
    /// The Forge data folder the server connects through.
    pub data_dir: PathBuf,
    /// Turn-scoped capability. It is intentionally in argv exactly once.
    pub cap: McpCap,
    /// Tool groups this capability may use.
    pub scope: McpScope,
    /// Maximum `subagent_wait` budget the server accepts.
    pub max_wait_s: u32,
}

impl McpAttach {
    /// Engine-facing tool names allowed for this attachment, derived from its scope.
    pub fn allowed_tools(&self) -> Vec<String> {
        self.scope.engine_tool_names()
    }

    /// Arguments after the executable for `forge mcp-serve`.
    pub fn server_args(&self) -> Vec<String> {
        vec![
            "mcp-serve".to_owned(),
            "--data-dir".to_owned(),
            self.data_dir.to_string_lossy().into_owned(),
            "--cap".to_owned(),
            self.cap.as_str().to_owned(),
            "--tool-groups".to_owned(),
            self.scope.as_tool_groups().to_owned(),
            "--max-wait-s".to_owned(),
            self.max_wait_s.to_string(),
        ]
    }
}

/// One turn request.
#[derive(Debug, Clone)]
pub struct TurnRequest {
    /// The prompt text.
    pub prompt: String,
    /// Model override; the engine default applies when absent.
    pub model: Option<String>,
    /// Resume an earlier engine session.
    pub resume: Option<ResumeToken>,
    /// What the turn may do. Defaults to `ReadOnly`.
    pub mode: TurnMode,
    /// Effort override; ignored for engines without an effort flag.
    pub effort: Option<Effort>,
    /// Idle/ceiling/grace limits for this turn.
    pub timeouts: TimeoutPolicy,
    /// The per-turn Forge MCP server. Pair-lead Build turns carry Hydra and index
    /// tools; other supported turns carry the read-only index tool.
    pub mcp: Option<McpAttach>,
}

/// Timeout limits for one turn. Idle resets on any output bytes; ceiling is total
/// wall time; kill grace is how long a terminating tree gets before it is killed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeoutPolicy {
    /// Maximum silence before the turn is ended.
    pub idle: Duration,
    /// Maximum total wall time.
    pub ceiling: Duration,
    /// Grace period between terminate and kill.
    pub kill_grace: Duration,
}

impl Default for TimeoutPolicy {
    fn default() -> Self {
        TimeoutPolicy {
            idle: Duration::from_secs(10 * 60),
            ceiling: Duration::from_secs(4 * 60 * 60),
            kill_grace: Duration::from_secs(2),
        }
    }
}

/// A running turn. Internally it moves `Starting -> Running -> Ended(TurnEnd)`; every
/// started turn emits exactly one terminal `EngineEvent::Exited`.
pub struct Turn {
    events: tokio::sync::mpsc::Receiver<EngineEvent>,
    completion: tokio::sync::oneshot::Receiver<Result<TurnEnd, EngineError>>,
    control: TurnControl,
}

impl Turn {
    /// Build a turn from its channels. Only the runner constructs turns.
    // Dead until slice B lands the runner; part of the crate-internal contract.
    #[allow(dead_code)]
    pub(crate) fn new(
        events: tokio::sync::mpsc::Receiver<EngineEvent>,
        completion: tokio::sync::oneshot::Receiver<Result<TurnEnd, EngineError>>,
        control: TurnControl,
    ) -> Self {
        Turn {
            events,
            completion,
            control,
        }
    }

    /// A clonable control handle for interrupting and inspecting the turn.
    pub fn control(&self) -> TurnControl {
        self.control.clone()
    }

    /// The next event, or `None` once the stream is closed after `Exited`.
    pub async fn next_event(&mut self) -> Option<EngineEvent> {
        self.events.recv().await
    }

    /// Wait for completion. Borrows the turn so queued events stay drainable afterwards.
    pub async fn wait(&mut self) -> Result<TurnEnd, EngineError> {
        match (&mut self.completion).await {
            Ok(result) => result,
            Err(_) => Err(EngineError::Process(
                "runner ended without reporting an outcome".to_string(),
            )),
        }
    }
}

/// Shared interrupt flag and phase state behind [`TurnControl`].
pub(crate) struct TurnShared {
    pub(crate) interrupt: AtomicBool,
    pub(crate) phase: std::sync::Mutex<TurnPhase>,
}

/// A clonable handle to control a running turn. `interrupt` is idempotent.
#[derive(Clone)]
pub struct TurnControl {
    pub(crate) shared: Arc<TurnShared>,
}

impl TurnControl {
    /// Build a control in the `Starting` phase. Only the runner constructs controls.
    // Dead until slice B lands the runner; part of the crate-internal contract.
    #[allow(dead_code)]
    pub(crate) fn new() -> Self {
        TurnControl {
            shared: Arc::new(TurnShared {
                interrupt: AtomicBool::new(false),
                phase: std::sync::Mutex::new(TurnPhase::Starting),
            }),
        }
    }

    /// Ask the turn to stop. Idempotent: repeated calls have no extra effect.
    pub fn interrupt(&self) {
        self.shared.interrupt.store(true, Ordering::SeqCst);
    }

    /// The current phase of the turn state machine.
    pub fn phase(&self) -> TurnPhase {
        self.shared
            .phase
            .lock()
            .map(|p| *p)
            .unwrap_or(TurnPhase::Ended(TurnEnd::Failed {
                kind: forge_core::engine::EngineErrorKind::Internal,
            }))
    }

    /// Record a phase transition. Only the runner drives the state machine.
    // Dead until slice B lands the runner; part of the crate-internal contract.
    #[allow(dead_code)]
    pub(crate) fn set_phase(&self, phase: TurnPhase) {
        if let Ok(mut p) = self.shared.phase.lock() {
            *p = phase;
        }
    }

    /// Whether interrupt was requested.
    // Dead until slice B lands the runner; part of the crate-internal contract.
    #[allow(dead_code)]
    pub(crate) fn interrupt_requested(&self) -> bool {
        self.shared.interrupt.load(Ordering::SeqCst)
    }
}

/// The turn state machine. Exactly one `Ended` state is ever reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnPhase {
    /// Process or request not yet started.
    Starting,
    /// The turn is live.
    Running,
    /// Terminal state.
    Ended(TurnEnd),
}
