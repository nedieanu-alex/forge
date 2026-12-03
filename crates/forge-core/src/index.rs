//! Code-index domain types. These types are pure data and validation; backends and IO live in
//! `forge-index`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ProjectId;

/// Which index backend is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexKind {
    /// No backend is installed or enabled.
    None,
    /// The external CodeGraph binary.
    CodeGraph,
}

/// A validated repository root: absolute, canonical and an existing directory.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct RepoRoot(PathBuf);

impl RepoRoot {
    /// Validate and canonicalize a repository root.
    pub fn new(path: impl Into<PathBuf>) -> Result<Self, InvalidIndexInput> {
        let path = path.into();
        if !path.is_absolute() {
            return Err(InvalidIndexInput::new("repository root must be absolute"));
        }
        if !path.is_dir() {
            return Err(InvalidIndexInput::new(
                "repository root must be an existing directory",
            ));
        }
        let canonical = path.canonicalize().map_err(|err| {
            InvalidIndexInput::new(format!("repository root cannot be canonicalized: {err}"))
        })?;
        Ok(RepoRoot(canonical))
    }

    /// The canonical root path.
    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Consume the root and return its path.
    pub fn into_path(self) -> PathBuf {
        self.0
    }
}

impl<'de> Deserialize<'de> for RepoRoot {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let path = PathBuf::deserialize(deserializer)?;
        Self::new(path).map_err(serde::de::Error::custom)
    }
}

/// Derived state of one project's index. It is never persisted as truth.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum IndexPhase {
    /// No backend is installed.
    NotInstalled,
    /// Automatic indexing is off.
    Off,
    /// Work is accepted but waiting for the single worker.
    Queued,
    /// A full build is running.
    Building {
        /// Percent complete when the backend reports one.
        pct: Option<u8>,
    },
    /// The index is ready.
    Ready {
        /// Indexed file count.
        files: u32,
        /// Indexed symbol count.
        symbols: u32,
        /// Last successful sync, unix milliseconds.
        synced_ms: i64,
    },
    /// Incremental sync is running.
    Syncing {
        /// Indexed file count known before the sync.
        files: u32,
    },
    /// Files changed after the last successful sync.
    Stale {
        /// When the first unsynced change was noticed, unix milliseconds.
        since_ms: i64,
    },
    /// The last build or sync failed. Sticky until refresh or a changed fingerprint.
    Failed {
        /// Short user-readable failure.
        message: String,
    },
}

/// Daemon-wide index status for the status chip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexView {
    /// Active backend kind.
    pub backend: IndexKind,
    /// Backend version when installed.
    pub version: Option<String>,
    /// Whether automatic indexing is enabled.
    pub auto: bool,
    /// Per-project phases.
    pub projects: Vec<(ProjectId, IndexPhase)>,
}

/// A validated explore query: non-empty, at most 2000 bytes, with no NUL.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct ExploreQuery(String);

impl ExploreQuery {
    /// Longest accepted query in bytes.
    pub const MAX_LEN: usize = 2_000;

    /// Validate a query.
    pub fn new(text: impl Into<String>) -> Result<Self, InvalidIndexInput> {
        let text = text.into();
        if text.is_empty() {
            return Err(InvalidIndexInput::new("explore query must not be empty"));
        }
        if text.len() > Self::MAX_LEN {
            return Err(InvalidIndexInput::new("explore query is over 2000 bytes"));
        }
        if text.contains('\0') {
            return Err(InvalidIndexInput::new("explore query must not contain NUL"));
        }
        Ok(ExploreQuery(text))
    }

    /// The query text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consume the query and return its text.
    pub fn into_string(self) -> String {
        self.0
    }
}

impl TryFrom<String> for ExploreQuery {
    type Error = InvalidIndexInput;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl TryFrom<&str> for ExploreQuery {
    type Error = InvalidIndexInput;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl<'de> Deserialize<'de> for ExploreQuery {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        Self::new(text).map_err(serde::de::Error::custom)
    }
}

/// Largest explore answer passed across IPC.
pub const EXPLORE_TEXT_CAP_BYTES: usize = 64 * 1024;
const TRUNCATED_NOTICE: &str = "\n… index answer truncated to 64 KiB\n";

/// One explore answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Explored {
    /// Answer text, capped at [`EXPLORE_TEXT_CAP_BYTES`].
    pub text: String,
    /// Whether the answer may omit very recent edits.
    pub stale: bool,
}

impl Explored {
    /// Build an answer, truncating oversize backend output at the wire cap.
    pub fn new(text: impl Into<String>, stale: bool) -> Self {
        let mut text = text.into();
        if text.len() > EXPLORE_TEXT_CAP_BYTES {
            let body_cap = EXPLORE_TEXT_CAP_BYTES.saturating_sub(TRUNCATED_NOTICE.len());
            let mut cut = body_cap;
            while cut > 0 && !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
            text.push_str(TRUNCATED_NOTICE);
        }
        Explored { text, stale }
    }
}

/// Static MCP-tool description of a backend's explore operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExploreTool {
    /// Tool name agents see.
    pub name: String,
    /// Tool description agents see.
    pub description: String,
}

impl ExploreTool {
    /// The CodeGraph explore tool metadata shared by the backend and Forge's MCP server.
    pub fn codegraph() -> Self {
        ExploreTool {
            name: "codegraph_explore".into(),
            description: "Explore the repository's CodeGraph index with a natural-language code question. Answers reflect the project root index and may omit a head's uncommitted worktree edits.".into(),
        }
    }
}

impl IndexKind {
    /// Static explore-tool metadata for this backend, when it has one.
    pub fn explore_tool(self) -> Option<ExploreTool> {
        match self {
            IndexKind::None => None,
            IndexKind::CodeGraph => Some(ExploreTool::codegraph()),
        }
    }
}

/// What an install would download and where it would put it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallPlan {
    /// Pinned backend version.
    pub version: String,
    /// Exact download URL.
    pub url: String,
    /// Exact archive size in bytes.
    pub size: u64,
    /// User-chosen install parent folder.
    pub dest: PathBuf,
    /// Expected lowercase hex SHA-256 of the archive.
    pub sha256: String,
}

/// One index operation requested over IPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "index_op", rename_all = "snake_case")]
pub enum IndexCall {
    /// Read daemon-wide status.
    Status,
    /// Plan an install without network or disk writes.
    InstallPlan {
        /// User-chosen install parent folder.
        dest: PathBuf,
    },
    /// Install the pinned backend.
    Install {
        /// User-chosen install parent folder.
        dest: PathBuf,
        /// Version the user was shown; must match the pin.
        version: String,
        /// Whether the user explicitly confirmed a system-drive destination.
        c_confirmed: bool,
    },
    /// Refresh one project. `full` rebuilds instead of incremental sync.
    Refresh {
        /// Project to refresh.
        project: ProjectId,
        /// Whether this is a full rebuild.
        full: bool,
    },
    /// Turn automatic indexing on or off.
    SetAuto {
        /// New automatic-indexing state.
        auto: bool,
    },
    /// Explore the project index. The project is supplied by the caller's capability, not here.
    Explore {
        /// Query text.
        query: ExploreQuery,
    },
}

/// Successful index answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "index_r", rename_all = "snake_case")]
pub enum IndexReply {
    /// Daemon-wide status.
    View {
        /// The status view.
        view: IndexView,
    },
    /// Install plan.
    Plan {
        /// The install plan.
        plan: InstallPlan,
    },
    /// Install completed.
    Installed {
        /// The status after install.
        view: IndexView,
    },
    /// Explore answer.
    Explored {
        /// The answer.
        explored: Explored,
    },
    /// Mutation accepted.
    Ok,
}

/// Domain failures an index caller can act on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "index_error", rename_all = "snake_case")]
pub enum IndexError {
    /// No backend is installed.
    #[error("the code index is not installed")]
    NotInstalled,
    /// The index is being built.
    #[error("the index is being built")]
    Building,
    /// The index service is busy.
    #[error("the index service is busy")]
    Busy,
    /// Validation or policy refused the call.
    #[error("{0}")]
    Refused(String),
    /// The backend failed.
    #[error("index backend: {0}")]
    Backend(String),
    /// File or network IO failed.
    #[error("{path}: {message}")]
    Io {
        /// Path involved in the failure.
        path: PathBuf,
        /// IO error text.
        message: String,
    },
}

impl IndexError {
    /// Build an IO variant without exposing OS error types in the domain enum.
    pub fn io(path: impl Into<PathBuf>, source: &std::io::Error) -> Self {
        IndexError::Io {
            path: path.into(),
            message: source.to_string(),
        }
    }
}

/// Validation failure for a newtype constructor.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct InvalidIndexInput(String);

impl InvalidIndexInput {
    fn new(text: impl Into<String>) -> Self {
        InvalidIndexInput(text.into())
    }
}

impl Serialize for InvalidIndexInput {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explore_query_rejects_empty_and_nul() {
        assert!(ExploreQuery::new("").is_err());
        assert!(ExploreQuery::new("bad\0query").is_err());
        assert!(ExploreQuery::new("x".repeat(2001)).is_err());
        assert!(ExploreQuery::new("find the index owner").is_ok());
    }

    #[test]
    fn repo_root_must_be_absolute_dir() {
        assert!(RepoRoot::new(PathBuf::from("relative")).is_err());
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let root = RepoRoot::new(cwd).unwrap_or_else(|err| panic!("{err}"));
        assert!(root.path().is_absolute());
        assert!(root.path().is_dir());
    }

    #[test]
    fn explored_caps_large_text() {
        let explored = Explored::new("x".repeat(EXPLORE_TEXT_CAP_BYTES + 100), false);
        assert!(explored.text.len() <= EXPLORE_TEXT_CAP_BYTES);
        assert!(explored.text.contains("truncated"));
    }
}
