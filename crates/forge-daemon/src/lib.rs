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

pub mod browser_wire;
pub mod client;
mod frame;
pub mod hub;
pub mod hydra_wire;
pub mod index_wire;
mod lock;
pub mod repo;
mod server;
pub mod terminals;
mod token;
mod transport;
pub mod turns;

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

/// Errors from running the daemon.
#[derive(Debug, thiserror::Error)]
pub enum DaemonError {
    /// Another daemon already serves this data folder.
    #[error("a daemon is already running for this data folder")]
    AlreadyRunning,
    /// An I/O call failed.
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    /// A Forge path could not be built.
    #[error("paths: {0}")]
    Paths(#[from] PathsError),
    /// The store failed.
    #[error("store: {0}")]
    Store(#[from] StoreError),
    /// The token could not be created or read.
    #[error("token: {0}")]
    Token(String),
    /// Git checkpointing could not be initialized.
    #[error("git: {0}")]
    Git(#[from] forge_git::GitError),
}

/// Counts work the daemon must not exit under (agent runs, schedulers). While any
/// [`BusyGuard`] is alive the idle timer does not run.
#[derive(Debug, Clone, Default)]
pub struct BusyCounter(Arc<AtomicUsize>);

impl BusyCounter {
    /// A new counter at zero.
    pub fn new() -> Self {
        Self::default()
    }

    /// Mark one unit of work running until the guard drops.
    pub fn guard(&self) -> BusyGuard {
        self.0.fetch_add(1, Ordering::SeqCst);
        BusyGuard(Arc::clone(&self.0))
    }

    /// How many guards are alive.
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

/// How the daemon runs.
#[derive(Debug, Clone)]
pub struct DaemonConfig {
    /// The data folder it serves.
    pub data: DataDir,
    /// How long a new connection has to send `Hello`.
    pub hello_timeout: Duration,
    /// Exit after this long with no client and nothing running; `None` never exits on idle.
    pub idle_exit: Option<Duration>,
    /// Longest accepted frame in bytes.
    pub max_frame_bytes: usize,
    /// Work that keeps the daemon alive.
    pub busy: BusyCounter,
    /// Engine driver override. `None` uses detected CLIs lazily.
    pub turn_driver: Option<Arc<dyn turns::TurnDriver>>,
    /// Browser service factory override. `None` launches real Chrome lazily.
    pub browser_factory: Option<Arc<dyn browser_wire::BrowserFactory>>,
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
    fn default_idle_exit_is_ten_minutes() {
        assert_eq!(DEFAULT_IDLE_EXIT, Duration::from_secs(600));
    }
}
