//! Code index backends. Policy such as queueing, debounce and install orchestration belongs
//! to the daemon-side service; this crate owns the swappable backend boundary and installer.

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use forge_core::index::{ExploreTool, IndexError, IndexKind};

pub mod codegraph;
pub mod dirty;
#[cfg(any(test, feature = "test-support"))]
pub mod fake;
pub mod gitignore;
pub mod install;
pub mod none;
pub mod pins;
pub mod queue;
pub mod service;

pub use codegraph::CodeGraph;
#[cfg(any(test, feature = "test-support"))]
pub use fake::FakeIndex;
pub use none::NoIndex;
pub use service::{IndexService, ServiceConfig};

/// Boxed future used by the object-safe backend trait.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the backend sees on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskState {
    /// No index exists.
    Absent,
    /// An index exists but cannot be used and must be rebuilt.
    Invalid {
        /// Short backend or validation reason.
        reason: String,
    },
    /// A usable index exists.
    Present {
        /// Indexed file count.
        files: u32,
        /// Indexed symbol count.
        symbols: u32,
    },
}

/// Statistics from a full build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildStats {
    /// Indexed files.
    pub files: u32,
    /// Indexed symbols.
    pub symbols: u32,
}

/// Statistics from an incremental sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncStats {
    /// Indexed files after sync.
    pub files: u32,
    /// Indexed symbols after sync.
    pub symbols: u32,
    /// Whether the backend changed the index.
    pub changed: bool,
}

/// Progress callback passed to potentially long builds.
pub trait Progress: Send + Sync {
    /// Report percent complete when known, plus a short phase message.
    fn report(&self, pct: Option<u8>, message: &str);
}

/// A progress sink that discards reports.
pub struct NoProgress;

impl Progress for NoProgress {
    fn report(&self, _pct: Option<u8>, _message: &str) {}
}

/// Cooperative cancellation shared by backend operations.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    /// Create a live token.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancel the operation. Repeating this is a no-op.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// Whether cancellation was requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// The backend boundary seen by the indexing service.
pub trait Index: Send + Sync {
    /// Backend kind.
    fn kind(&self) -> IndexKind;

    /// Static description of the explore tool this backend offers.
    fn explore_tool(&self) -> ExploreTool;

    /// Inspect the index on disk.
    fn status<'a>(
        &'a self,
        root: &'a forge_core::index::RepoRoot,
    ) -> BoxFuture<'a, Result<DiskState, IndexError>>;

    /// Build or rebuild the whole index.
    fn build<'a>(
        &'a self,
        root: &'a forge_core::index::RepoRoot,
        progress: &'a dyn Progress,
        cancel: &'a CancelToken,
    ) -> BoxFuture<'a, Result<BuildStats, IndexError>>;

    /// Incrementally sync the index.
    fn sync<'a>(
        &'a self,
        root: &'a forge_core::index::RepoRoot,
        cancel: &'a CancelToken,
    ) -> BoxFuture<'a, Result<SyncStats, IndexError>>;

    /// Answer one natural-language code question.
    fn explore<'a>(
        &'a self,
        root: &'a forge_core::index::RepoRoot,
        query: &'a forge_core::index::ExploreQuery,
    ) -> BoxFuture<'a, Result<forge_core::index::Explored, IndexError>>;
}

/// A validated existing executable file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledBinary(PathBuf);

impl InstalledBinary {
    /// Validate an executable path without running it.
    pub fn new(path: impl Into<PathBuf>) -> Result<Self, IndexError> {
        let path = path.into();
        if !path.is_absolute() {
            return Err(IndexError::Refused(
                "codegraph binary path must be absolute".into(),
            ));
        }
        if !path.is_file() {
            return Err(IndexError::NotInstalled);
        }
        Ok(InstalledBinary(path))
    }

    /// The executable path.
    pub fn path(&self) -> &Path {
        &self.0
    }
}
