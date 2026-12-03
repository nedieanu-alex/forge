//! Deterministic in-memory backend used by tests and the benchmark harness. It does real
//! lexical scanning of repository files but has no on-disk index of its own.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use forge_core::index::{ExploreTool, Explored, IndexError, IndexKind, RepoRoot};

use crate::{BoxFuture, BuildStats, CancelToken, DiskState, Index, Progress, SyncStats};

/// A lexical fake index. It is small on purpose: enough behavior to exercise service policy,
/// never a substitute for CodeGraph.
#[derive(Debug, Default)]
pub struct FakeIndex {
    files: Mutex<BTreeMap<PathBuf, String>>,
}

impl FakeIndex {
    /// Create an empty fake backend.
    pub fn new() -> Self {
        Self::default()
    }

    fn scan(&self, root: &RepoRoot) -> Result<BTreeMap<PathBuf, String>, IndexError> {
        let mut files = BTreeMap::new();
        scan_dir(root.path(), root.path(), &mut files)?;
        Ok(files)
    }

    fn lock_files(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, BTreeMap<PathBuf, String>>, IndexError> {
        self.files
            .lock()
            .map_err(|_| IndexError::Backend("fake index lock is poisoned".into()))
    }
}

impl Index for FakeIndex {
    fn kind(&self) -> IndexKind {
        IndexKind::CodeGraph
    }

    fn explore_tool(&self) -> ExploreTool {
        ExploreTool {
            name: "codegraph_explore".into(),
            description: "Explore the repository code index with a natural-language question."
                .into(),
        }
    }

    fn status<'a>(&'a self, _root: &'a RepoRoot) -> BoxFuture<'a, Result<DiskState, IndexError>> {
        Box::pin(async move {
            let files = self.lock_files()?;
            if files.is_empty() {
                Ok(DiskState::Absent)
            } else {
                let symbols = files
                    .values()
                    .flat_map(|text| text.lines())
                    .filter(|line| {
                        line.contains("fn ")
                            || line.contains("class ")
                            || line.contains("function ")
                    })
                    .count();
                Ok(DiskState::Present {
                    files: file_count(files.len()),
                    symbols: file_count(symbols),
                })
            }
        })
    }

    fn build<'a>(
        &'a self,
        root: &'a RepoRoot,
        progress: &'a dyn Progress,
        cancel: &'a CancelToken,
    ) -> BoxFuture<'a, Result<BuildStats, IndexError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(IndexError::Refused("operation cancelled".into()));
            }
            progress.report(Some(0), "scanning files");
            let scanned = self.scan(root)?;
            let files = file_count(scanned.len());
            let symbols = scanned
                .values()
                .flat_map(|text| text.lines())
                .filter(|line| {
                    line.contains("fn ") || line.contains("class ") || line.contains("function ")
                })
                .count();
            *self.lock_files()? = scanned;
            progress.report(Some(100), "scan complete");
            Ok(BuildStats {
                files,
                symbols: file_count(symbols),
            })
        })
    }

    fn sync<'a>(
        &'a self,
        root: &'a RepoRoot,
        cancel: &'a CancelToken,
    ) -> BoxFuture<'a, Result<SyncStats, IndexError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(IndexError::Refused("operation cancelled".into()));
            }
            let scanned = self.scan(root)?;
            let files = file_count(scanned.len());
            let symbols = scanned
                .values()
                .flat_map(|text| text.lines())
                .filter(|line| {
                    line.contains("fn ") || line.contains("class ") || line.contains("function ")
                })
                .count();
            let mut current = self.lock_files()?;
            let changed = *current != scanned;
            *current = scanned;
            Ok(SyncStats {
                files,
                symbols: file_count(symbols),
                changed,
            })
        })
    }

    fn explore<'a>(
        &'a self,
        _root: &'a RepoRoot,
        query: &'a forge_core::index::ExploreQuery,
    ) -> BoxFuture<'a, Result<Explored, IndexError>> {
        Box::pin(async move {
            let files = self.lock_files()?;
            if files.is_empty() {
                return Err(IndexError::NotInstalled);
            }
            let needle = query.as_str().to_lowercase();
            let mut answer = String::new();
            for (path, text) in files.iter() {
                for (line_no, line) in text.lines().enumerate() {
                    if line.to_lowercase().contains(&needle) {
                        answer.push_str(&format!(
                            "{}:{}: {}\n",
                            path.display(),
                            line_no + 1,
                            line.trim()
                        ));
                    }
                    if answer.len() > 16 * 1024 {
                        break;
                    }
                }
            }
            if answer.is_empty() {
                answer = "No relevant code found".into();
            }
            Ok(Explored::new(answer, false))
        })
    }
}

fn file_count(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn scan_dir(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<PathBuf, String>,
) -> Result<(), IndexError> {
    let entries = std::fs::read_dir(dir).map_err(|err| IndexError::io(dir, &err))?;
    for entry in entries {
        let entry = entry.map_err(|err| IndexError::io(dir, &err))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if matches!(
            name.as_str(),
            ".git" | ".codegraph" | ".forge" | "target" | "node_modules"
        ) {
            continue;
        }
        let meta = entry
            .metadata()
            .map_err(|err| IndexError::io(&path, &err))?;
        if meta.is_dir() {
            scan_dir(root, &path, out)?;
        } else if meta.is_file() && meta.len() <= 1024 * 1024 {
            let bytes = std::fs::read(&path).map_err(|err| IndexError::io(&path, &err))?;
            if bytes.contains(&0) {
                continue;
            }
            if let Ok(text) = String::from_utf8(bytes) {
                let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
                out.insert(relative, text);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NoProgress;

    #[tokio::test]
    async fn fake_backend_roundtrip() {
        let temp = tempfile::tempdir().expect("temp");
        std::fs::write(temp.path().join("main.rs"), "fn initial_symbol() {}\n").expect("write");
        let root = RepoRoot::new(temp.path()).expect("root");
        let backend = FakeIndex::new();
        let cancel = CancelToken::new();
        assert!(matches!(backend.status(&root).await, Ok(DiskState::Absent)));
        let built = backend
            .build(&root, &NoProgress, &cancel)
            .await
            .expect("build");
        assert_eq!(built.files, 1);
        assert!(matches!(
            backend.status(&root).await,
            Ok(DiskState::Present { files: 1, .. })
        ));

        std::fs::write(
            temp.path().join("main.rs"),
            "fn initial_symbol() {}\nfn replacement_symbol() {}\n",
        )
        .expect("edit");
        let synced = backend.sync(&root, &cancel).await.expect("sync");
        assert!(synced.changed);
        let query = forge_core::index::ExploreQuery::new("replacement_symbol").expect("query");
        let explored = backend.explore(&root, &query).await.expect("explore");
        assert!(explored.text.contains("main.rs:2"), "{}", explored.text);
    }
}
