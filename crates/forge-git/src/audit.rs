//! Snapshot/compare auditing for writes a head made outside its own worktree.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::GitError;
use crate::worktree::Worktrees;

/// A before-turn audit snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscapeAudit {
    repo: PathBuf,
    trees: BTreeMap<PathBuf, String>,
    git_metadata: String,
}

/// Paths whose contents changed between two audit snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscapeReport {
    /// Monitored checkout or worktree paths whose tree oid changed.
    pub escaped_paths: Vec<PathBuf>,
    /// Whether shared git hooks or config changed.
    pub git_metadata_changed: bool,
}

impl EscapeAudit {
    /// Capture tree oids for `paths` plus the repository's hooks/config fingerprint.
    pub async fn capture(
        git: &Worktrees,
        repo: &Path,
        paths: &[PathBuf],
    ) -> Result<Self, GitError> {
        let mut trees = BTreeMap::new();
        for path in paths {
            trees.insert(path.clone(), git.tree_oid(path).await?);
        }
        Ok(EscapeAudit {
            repo: repo.to_path_buf(),
            trees,
            git_metadata: git.hooks_fingerprint(repo).await?,
        })
    }

    /// Compare the current state with this snapshot.
    pub async fn compare(&self, git: &Worktrees) -> Result<EscapeReport, GitError> {
        let mut escaped_paths = Vec::new();
        for (path, before) in &self.trees {
            if git.tree_oid(path).await? != *before {
                escaped_paths.push(path.clone());
            }
        }
        Ok(EscapeReport {
            escaped_paths,
            git_metadata_changed: git.hooks_fingerprint(&self.repo).await? != self.git_metadata,
        })
    }
}

impl Worktrees {
    /// Hash the whole visible work tree through a private index without touching its real index.
    pub async fn tree_oid(&self, path: &Path) -> Result<String, GitError> {
        let index = self.runner().temp_path("audit-index");
        let _ = std::fs::remove_file(&index);
        self.runner()
            .ok(
                path,
                &[OsString::from("add"), OsString::from("-A")],
                Some(&index),
            )
            .await?;
        let tree = self
            .runner()
            .stdout(path, &[OsString::from("write-tree")], Some(&index))
            .await;
        let _ = std::fs::remove_file(&index);
        tree
    }

    /// Fingerprint the shared hooks directory and git config. Any content, name, addition or
    /// removal changes the fingerprint.
    pub async fn hooks_fingerprint(&self, repo: &Path) -> Result<String, GitError> {
        let common = self.common_git_dir(repo).await?;
        let mut hash = FNV_OFFSET;
        let hooks = common.join("hooks");
        let mut entries = Vec::new();
        match std::fs::read_dir(&hooks) {
            Ok(read_dir) => {
                for entry in read_dir {
                    entries.push(entry?);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(GitError::Io(err)),
        }
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let name = entry.file_name().to_string_lossy().as_bytes().to_vec();
            mix(&mut hash, b"hook-name");
            mix(&mut hash, &(name.len() as u64).to_le_bytes());
            mix(&mut hash, &name);
            let file_type = entry.file_type()?;
            if file_type.is_file() || file_type.is_symlink() {
                let bytes = std::fs::read(entry.path())?;
                mix(&mut hash, b"hook-content");
                mix(&mut hash, &(bytes.len() as u64).to_le_bytes());
                mix(&mut hash, &bytes);
            } else {
                mix(&mut hash, b"hook-nonfile");
            }
        }
        mix(&mut hash, b"config");
        match std::fs::read(common.join("config")) {
            Ok(bytes) => {
                mix(&mut hash, &(bytes.len() as u64).to_le_bytes());
                mix(&mut hash, &bytes);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => mix(&mut hash, b"absent"),
            Err(err) => return Err(GitError::Io(err)),
        }
        Ok(format!("{hash:016x}"))
    }
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn mix(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(FNV_PRIME);
    }
}
