//! The no-index backend used before CodeGraph is installed and when indexing is off.

use forge_core::index::{ExploreTool, IndexError, IndexKind};

use crate::{BoxFuture, BuildStats, CancelToken, DiskState, Index, Progress, SyncStats};

/// Backend that owns no files and always reports the index as absent.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoIndex;

impl Index for NoIndex {
    fn kind(&self) -> IndexKind {
        IndexKind::None
    }

    fn explore_tool(&self) -> ExploreTool {
        ExploreTool {
            name: "codegraph_explore".into(),
            description:
                "Explore the repository code index. Unavailable until CodeGraph is installed."
                    .into(),
        }
    }

    fn status<'a>(
        &'a self,
        _root: &'a forge_core::index::RepoRoot,
    ) -> BoxFuture<'a, Result<DiskState, IndexError>> {
        Box::pin(async { Ok(DiskState::Absent) })
    }

    fn build<'a>(
        &'a self,
        _root: &'a forge_core::index::RepoRoot,
        _progress: &'a dyn Progress,
        _cancel: &'a CancelToken,
    ) -> BoxFuture<'a, Result<BuildStats, IndexError>> {
        Box::pin(async { Err(IndexError::NotInstalled) })
    }

    fn sync<'a>(
        &'a self,
        _root: &'a forge_core::index::RepoRoot,
        _cancel: &'a CancelToken,
    ) -> BoxFuture<'a, Result<SyncStats, IndexError>> {
        Box::pin(async { Err(IndexError::NotInstalled) })
    }

    fn explore<'a>(
        &'a self,
        _root: &'a forge_core::index::RepoRoot,
        _query: &'a forge_core::index::ExploreQuery,
    ) -> BoxFuture<'a, Result<forge_core::index::Explored, IndexError>> {
        Box::pin(async { Err(IndexError::NotInstalled) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn none_backend_explore_is_empty() {
        let root =
            forge_core::index::RepoRoot::new(std::env::current_dir().expect("cwd")).expect("root");
        let backend = NoIndex;
        assert!(matches!(backend.status(&root).await, Ok(DiskState::Absent)));
        let query = forge_core::index::ExploreQuery::new("anything").expect("query");
        assert!(matches!(
            backend.explore(&root, &query).await,
            Err(IndexError::NotInstalled)
        ));
    }
}
