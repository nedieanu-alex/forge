//! Tokio runtime, IPC server, event hub (pub/sub plus persisted events), schedulers.
//!
//! One daemon per data folder (single-instance file lock), reachable only through a named pipe
//! (Windows) or a Unix socket (macOS) inside the data folder, guarded by a token. No TCP.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use forge_core::ipc::{HELLO_TIMEOUT_MS, MAX_FRAME_BYTES};
use forge_paths::{DataDir, PathsError};
use forge_store::{Store, StoreError};

pub mod acp_agents;
pub mod browser_wire;
pub mod client;
mod compact_wire;
mod editor_wire;
mod frame;
mod handoff_wire;
pub mod hub;
pub mod hydra_wire;
pub mod index_wire;
mod ledger_wire;
mod lock;
pub mod model_lists;
pub mod repo;
mod server;
mod settings_wire;
mod surface_wire;
pub mod terminals;
mod token;
mod transcript_wire;
mod transport;
pub mod turns;
pub mod ui_wire;

pub use lock::InstanceLock;
#[cfg(debug_assertions)]
#[doc(hidden)]
pub use server::set_terminal_blocking_test_delay;
pub use server::{serve, serve_locked};
pub use token::Token;
#[doc(hidden)]
pub use transport::{Io, connect_raw};
pub use turns::{CliTurnDriver, TurnDriver, TurnService};

/// How long the daemon waits with no client and no running work before it exits.
pub const DEFAULT_IDLE_EXIT: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, thiserror::Error)]
pub enum DaemonError {
    /// Another daemon already serves this data folder.
    #[error("a daemon is already running for this data folder")]
    AlreadyRunning,
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("paths: {0}")]
    Paths(#[from] PathsError),
    #[error("store: {0}")]
    Store(#[from] StoreError),
    #[error("token: {0}")]
    Token(String),
    #[error("git: {0}")]
    Git(#[from] forge_git::GitError),
}

/// Counts work the daemon must not exit under (agent runs, schedulers). While any
/// [`BusyGuard`] is alive the idle timer does not run.
#[derive(Debug, Clone, Default)]
pub struct BusyCounter(Arc<AtomicUsize>);

impl BusyCounter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Mark one unit of work running until the guard drops.
    pub fn guard(&self) -> BusyGuard {
        self.0.fetch_add(1, Ordering::SeqCst);
        BusyGuard(Arc::clone(&self.0))
    }

    pub fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

/// Keeps the daemon alive while it exists.
#[derive(Debug)]
pub struct BusyGuard(Arc<AtomicUsize>);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone)]
pub struct DaemonConfig {
    pub data: DataDir,
    pub hello_timeout: Duration,
    /// Exit after this long with no client and nothing running; `None` never exits on idle.
    pub idle_exit: Option<Duration>,
    /// Longest accepted frame in bytes.
    pub max_frame_bytes: usize,
    pub busy: BusyCounter,
    /// Engine driver override. `None` uses detected CLIs lazily.
    pub turn_driver: Option<Arc<dyn turns::TurnDriver>>,
    /// Browser service factory override. `None` attaches to the Forge window's web views.
    pub browser_factory: Option<Arc<dyn browser_wire::BrowserFactory>>,
    /// Fetch the models.dev catalogue while "Update model lists" is on (D134). Only the real
    /// daemon sets this; tests never reach the network.
    pub model_lists_online: bool,
    pub ui_access_env: Option<String>,
    pub ui_forge_root: Option<std::path::PathBuf>,
    pub build: Option<String>,
}

pub fn build_identity(exe: &std::path::Path) -> Option<String> {
    let meta = std::fs::metadata(exe).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some(format!("{:x}-{:x}", meta.len(), modified.as_nanos()))
}

pub fn own_build_identity() -> Option<String> {
    static OWN: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    OWN.get_or_init(|| build_identity(&std::env::current_exe().ok()?))
        .clone()
}

impl DaemonConfig {
    /// Production defaults: 2 s hello, 10 min idle exit, 16 MiB frames.
    pub fn new(data: DataDir) -> Self {
        Self {
            data,
            hello_timeout: Duration::from_millis(HELLO_TIMEOUT_MS),
            idle_exit: Some(DEFAULT_IDLE_EXIT),
            max_frame_bytes: MAX_FRAME_BYTES,
            busy: BusyCounter::new(),
            turn_driver: None,
            browser_factory: None,
            model_lists_online: false,
            ui_access_env: ui_wire::env_value(),
            ui_forge_root: ui_wire::forge_source_root(),
            build: own_build_identity(),
        }
    }
}

/// Run the daemon on its own tokio runtime until it is asked to stop or goes idle.
///
/// The single-instance lock is taken first, so a daemon that will exit `AlreadyRunning` never
/// calls `open_store` (and so never migrates the database). The lock is released only after the
/// runtime, and every task on it, is gone.
pub fn run(
    config: DaemonConfig,
    open_store: impl FnOnce() -> Result<Arc<dyn Store>, DaemonError>,
) -> Result<(), DaemonError> {
    let lock = InstanceLock::acquire(&config.data)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let store = open_store()?;
    let result = runtime.block_on(serve_locked(
        &lock,
        config,
        store,
        std::future::pending::<()>(),
    ));
    drop(runtime);
    drop(lock);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_guard_counts_and_releases() {
        let busy = BusyCounter::new();
        assert_eq!(busy.count(), 0);
        let a = busy.guard();
        let b = busy.guard();
        assert_eq!(busy.count(), 2);
        drop(a);
        assert_eq!(busy.count(), 1);
        drop(b);
        assert_eq!(busy.count(), 0);
    }

    #[test]
    fn build_identity_follows_the_exe_file() {
        let dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!("build-id-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("forge-fake.exe");
        std::fs::write(&exe, b"one").unwrap();
        let first = build_identity(&exe).unwrap();
        assert_eq!(build_identity(&exe), Some(first.clone()));
        std::fs::write(&exe, b"rebuilt").unwrap();
        assert_ne!(build_identity(&exe), Some(first));
        assert_eq!(build_identity(&dir.join("missing.exe")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn default_idle_exit_is_ten_minutes() {
        assert_eq!(DEFAULT_IDLE_EXIT, Duration::from_secs(600));
    }
}
