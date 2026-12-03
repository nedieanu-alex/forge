//! Source-control request and reply types shared by the UI, daemon and git backend.

use serde::{Deserialize, Serialize};

use crate::{ProjectId, SessionId};

/// Which side of the index a diff or hunk belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffSide {
    /// Work tree compared with the index.
    Unstaged,
    /// Index compared with HEAD.
    Staged,
}

/// The state of one side of a status entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusState {
    /// No change on this side.
    Unmodified,
    /// Added file.
    Added,
    /// Modified file.
    Modified,
    /// Deleted file.
    Deleted,
    /// Renamed file.
    Renamed,
    /// Copied file.
    Copied,
    /// Untracked file.
    Untracked,
    /// Path with unresolved merge conflicts.
    Conflicted,
}

/// One path in `git status --porcelain=v2`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusEntry {
    /// Repo-relative path, using `/` separators.
    pub path: String,
    /// Index side of the porcelain XY code.
    pub index: StatusState,
    /// Work-tree side of the porcelain XY code.
    pub worktree: StatusState,
    /// Original path for a rename or copy.
    pub orig_path: Option<String>,
}

/// Repository status for the source-control panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoStatus {
    /// Current branch, or `None` when HEAD is detached.
    pub branch: Option<String>,
    /// Commit at HEAD, when the repository has one.
    pub head: Option<String>,
    /// Commits ahead of upstream.
    pub ahead: u32,
    /// Commits behind upstream.
    pub behind: u32,
    /// Changed paths in porcelain order.
    pub entries: Vec<StatusEntry>,
}

/// A stable reference to one hunk in one side's current diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HunkRef {
    /// Repo-relative file path.
    pub path: String,
    /// Staged or unstaged diff.
    pub side: DiffSide,
    /// Hash of the hunk header and body bytes, hex encoded.
    pub hash: String,
}

/// One unified-diff hunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    /// Zero-based hunk index inside the file diff.
    pub index: u32,
    /// The `@@ ... @@` header line.
    pub header: String,
    /// Stable content hash used by [`HunkRef`].
    pub hash: String,
    /// Hunk lines, including their leading diff marker.
    pub lines: Vec<String>,
}

/// A unified diff for one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    /// Repo-relative path requested by the caller.
    pub path: String,
    /// Staged or unstaged diff.
    pub side: DiffSide,
    /// Parsed hunks in file order.
    pub hunks: Vec<Hunk>,
    /// Whether git reported binary content.
    pub binary: bool,
}

/// A file or hunk mutation requested from the source-control panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StageOp {
    /// Stage one whole file.
    StageFile {
        /// Repo-relative path.
        path: String,
    },
    /// Unstage one whole file.
    UnstageFile {
        /// Repo-relative path.
        path: String,
    },
    /// Stage one hunk.
    StageHunk {
        /// Hunk identity from the current diff.
        hunk: HunkRef,
    },
    /// Unstage one hunk.
    UnstageHunk {
        /// Hunk identity from the current diff.
        hunk: HunkRef,
    },
    /// Discard one file's work-tree changes.
    DiscardFile {
        /// Repo-relative path.
        path: String,
    },
    /// Discard one unstaged hunk.
    DiscardHunk {
        /// Hunk identity from the current diff.
        hunk: HunkRef,
    },
}

/// The git object a file blob is read from. Keeping this as a closed domain type prevents
/// the UI from asking git for arbitrary object syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reference", rename_all = "snake_case")]
pub enum RepoBlobRef {
    /// The file at `HEAD`.
    Head,
    /// The file in one Forge checkpoint snapshot.
    Checkpoint {
        /// Owning Forge session.
        session: SessionId,
        /// Checkpoint number in that session.
        checkpoint: u32,
    },
}

/// One source-control request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "repo_op", rename_all = "snake_case")]
pub enum RepoRequest {
    /// Read one file blob at HEAD or a Forge checkpoint.
    Blob {
        /// Project whose root is the repository.
        project: ProjectId,
        /// Git object base to read.
        reference: RepoBlobRef,
        /// Repo-relative path.
        path: String,
    },
    /// Read status.
    Status {
        /// Project whose root is the repository.
        project: ProjectId,
    },
    /// Read one file diff.
    Diff {
        /// Project whose root is the repository.
        project: ProjectId,
        /// Repo-relative path.
        path: String,
        /// Staged or unstaged diff.
        side: DiffSide,
    },
    /// Stage, unstage or discard a file or hunk.
    Stage {
        /// Project whose root is the repository.
        project: ProjectId,
        /// The mutation.
        mutation: StageOp,
    },
    /// Commit the index.
    Commit {
        /// Project whose root is the repository.
        project: ProjectId,
        /// Commit message.
        message: String,
    },
    /// List branches.
    Branches {
        /// Project whose root is the repository.
        project: ProjectId,
    },
    /// Create a branch at HEAD without switching.
    CreateBranch {
        /// Project whose root is the repository.
        project: ProjectId,
        /// Branch name.
        name: String,
    },
    /// Switch branches, refused with a dirty tree.
    SwitchBranch {
        /// Project whose root is the repository.
        project: ProjectId,
        /// Branch name.
        name: String,
    },
}

/// Branch list answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchList {
    /// Current branch, or `None` for detached HEAD.
    pub current: Option<String>,
    /// Local branch short names.
    pub branches: Vec<String>,
}

/// What a file or hunk mutation changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeOutcome {
    /// Whether the operation applied changes. A repeated completed operation is a no-op.
    pub changed: bool,
    /// Hidden safety ref taken before a discard.
    pub safety_ref: Option<String>,
}

/// Successful source-control answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RepoOutcome {
    /// Answer to a blob read.
    Blob {
        /// Git object base that was read.
        reference: RepoBlobRef,
        /// Repo-relative path.
        path: String,
        /// Raw blob bytes. Text decoding is a UI/editor concern.
        data: Vec<u8>,
    },
    /// Answer to status.
    Status(RepoStatus),
    /// Answer to diff.
    Diff(FileDiff),
    /// Answer to a stage, unstage or discard mutation.
    Changed(ChangeOutcome),
    /// Commit created; the string is its oid.
    Committed {
        /// New commit oid.
        oid: String,
    },
    /// Branch list.
    Branches(BranchList),
    /// Branch created.
    BranchCreated,
    /// Branch switched.
    BranchSwitched,
}

/// Domain failures the source-control UI can act on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum RepoError {
    /// The hunk no longer matches the current diff; refresh and retry.
    #[error("the diff changed; refresh and retry")]
    Stale,
    /// Another git process holds the index lock.
    #[error("the git index is locked by another process")]
    IndexLocked,
    /// An agent turn is writing in this project.
    #[error("an agent is writing in this project")]
    BusyProject,
    /// The project root is not a git repository.
    #[error("this folder is not a git repository")]
    NotARepo,
    /// Git or validation refused the operation.
    #[error("{0}")]
    Refused(String),
}

/// Reply payload for every repo request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoReply {
    /// Domain result.
    pub result: Result<RepoOutcome, RepoError>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_wire_shapes_round_trip() {
        let request = RepoRequest::Stage {
            project: ProjectId(3),
            mutation: StageOp::StageFile {
                path: "src/main.rs".into(),
            },
        };
        let json = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<RepoRequest>(&json).unwrap(), request);

        let reply = RepoReply {
            result: Err(RepoError::BusyProject),
        };
        let json = serde_json::to_string(&reply).unwrap();
        assert_eq!(serde_json::from_str::<RepoReply>(&json).unwrap(), reply);
    }
}
