//! Daemon-owned source-control operations. Mutations are serialized per project and are
//! refused while an agent turn or rewind owns that project's work tree.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use forge_core::ProjectId;
use forge_core::ipc_repo::{
    ChangeOutcome, RepoError, RepoOutcome, RepoReply, RepoRequest, StageOp,
};
use forge_git::{GitError, Repo};
use tokio::sync::Mutex;

use crate::turns::TurnService;

/// Source-control facade behind IPC. The git crate owns argv and parsing; this service owns
/// project resolution, write refusal and per-repository mutation ordering.
#[derive(Clone)]
pub struct RepoService {
    git: Repo,
    turns: TurnService,
    mutation_locks: Arc<Mutex<HashMap<ProjectId, Arc<Mutex<()>>>>>,
}

impl RepoService {
    pub fn new(git: Repo, turns: TurnService) -> Self {
        RepoService {
            git,
            turns,
            mutation_locks: Arc::default(),
        }
    }

    /// Handle one repo IPC request. Domain failures stay inside `RepoReply` so the UI can
    /// distinguish stale hunks, locks and busy projects from transport failures.
    pub async fn handle(&self, request: RepoRequest) -> RepoReply {
        let project = request_project(&request);
        let root = match self.turns.project_root(project).await {
            Ok(root) => root,
            Err(err) => {
                return RepoReply {
                    result: Err(RepoError::Refused(err.to_string())),
                };
            }
        };
        let result = match request {
            RepoRequest::Blob {
                reference, path, ..
            } => self
                .git
                .blob(&root, reference, &path)
                .await
                .map(|data| RepoOutcome::Blob {
                    reference,
                    path,
                    data,
                })
                .map_err(repo_error),
            RepoRequest::Status { .. } => self
                .git
                .status(&root)
                .await
                .map(RepoOutcome::Status)
                .map_err(repo_error),
            RepoRequest::Diff { path, side, .. } => self
                .git
                .diff(&root, &path, side)
                .await
                .map(RepoOutcome::Diff)
                .map_err(repo_error),
            RepoRequest::Stage { mutation, .. } => {
                self.mutate(project, root, |git, root| async move {
                    stage_op(&git, &root, mutation)
                        .await
                        .map(RepoOutcome::Changed)
                })
                .await
            }
            RepoRequest::Commit { message, .. } => {
                self.mutate(project, root, |git, root| async move {
                    git.commit(&root, &message)
                        .await
                        .map(|oid| RepoOutcome::Committed { oid })
                })
                .await
            }
            RepoRequest::Branches { .. } => self
                .git
                .branches(&root)
                .await
                .map(RepoOutcome::Branches)
                .map_err(repo_error),
            RepoRequest::CreateBranch { name, .. } => {
                self.mutate(project, root, |git, root| async move {
                    git.create_branch(&root, &name)
                        .await
                        .map(|()| RepoOutcome::BranchCreated)
                })
                .await
            }
            RepoRequest::SwitchBranch { name, .. } => {
                self.mutate(project, root, |git, root| async move {
                    git.switch_branch(&root, &name)
                        .await
                        .map(|()| RepoOutcome::BranchSwitched)
                })
                .await
            }
        };
        RepoReply { result }
    }

    async fn mutate<F, Fut>(
        &self,
        project: ProjectId,
        root: PathBuf,
        op: F,
    ) -> Result<RepoOutcome, RepoError>
    where
        F: FnOnce(Repo, PathBuf) -> Fut,
        Fut: std::future::Future<Output = Result<RepoOutcome, GitError>>,
    {
        let actor = crate::surface_wire::current_actor();
        let lock = {
            let mut locks = self.mutation_locks.lock().await;
            Arc::clone(
                locks
                    .entry(project)
                    .or_insert_with(|| Arc::new(Mutex::new(()))),
            )
        };
        let _guard = lock.lock().await;
        if self.turns.project_busy_except(project, actor).await {
            return Err(RepoError::BusyProject);
        }
        op(self.git.clone(), root).await.map_err(repo_error)
    }
}

async fn stage_op(
    git: &Repo,
    root: &std::path::Path,
    op: StageOp,
) -> Result<ChangeOutcome, GitError> {
    match op {
        StageOp::StageFile { path } => git.stage_file(root, &path).await,
        StageOp::UnstageFile { path } => git.unstage_file(root, &path).await,
        StageOp::StageHunk { hunk } => git.stage_hunk(root, &hunk).await,
        StageOp::UnstageHunk { hunk } => git.unstage_hunk(root, &hunk).await,
        StageOp::DiscardFile { path } => git.discard_file(root, &path).await,
        StageOp::DiscardHunk { hunk } => git.discard_hunk(root, &hunk).await,
    }
}

fn request_project(request: &RepoRequest) -> ProjectId {
    match request {
        RepoRequest::Blob { project, .. }
        | RepoRequest::Status { project }
        | RepoRequest::Diff { project, .. }
        | RepoRequest::Stage { project, .. }
        | RepoRequest::Commit { project, .. }
        | RepoRequest::Branches { project }
        | RepoRequest::CreateBranch { project, .. }
        | RepoRequest::SwitchBranch { project, .. } => *project,
    }
}

fn repo_error(err: GitError) -> RepoError {
    match err {
        GitError::StaleHunk => RepoError::Stale,
        GitError::IndexLocked => RepoError::IndexLocked,
        GitError::NotARepo => RepoError::NotARepo,
        other => RepoError::Refused(other.to_string()),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::path::Path;

    use forge_core::agent::{AgentMode, StartTurn};
    use forge_core::engine::{Capabilities, EngineEvent, EngineKind};
    use forge_core::ipc::EngineInfo;
    use forge_core::ipc_repo::RepoReply;
    use forge_core::{ProjectId, SessionId};
    use forge_engines::backend::{BoxFuture, TurnRequest};
    use forge_paths::fence::ProcessFence;
    use forge_store::{SqliteStore, Store};
    use tokio::sync::mpsc;

    use super::*;
    use crate::BusyCounter;
    use crate::hub::EventHub;
    use crate::surface_wire::ACTOR;
    use crate::turns::{DrivenTurn, TurnDriver, TurnDriverError, TurnInterrupt};

    const CAPS: Capabilities = Capabilities {
        streaming_text: true,
        thinking: false,
        tool_calls: false,
        usage: true,
        exact_cost: false,
        resume: true,
        plan_usage: false,
        effort: false,
    };

    #[derive(Debug)]
    struct Hold;

    struct Open(mpsc::Sender<EngineEvent>);

    impl TurnInterrupt for Open {
        fn interrupt(&self) {
            let _ = self.0.try_send(EngineEvent::Exited {
                outcome: forge_core::engine::TurnEnd::Interrupted,
            });
        }
    }

    impl TurnDriver for Hold {
        fn engines<'a>(&'a self) -> BoxFuture<'a, Vec<EngineInfo>> {
            Box::pin(async {
                vec![EngineInfo {
                    kind: EngineKind::Claude,
                    command: "fake".into(),
                    installed: true,
                    version: Some("1".into()),
                    capabilities: CAPS,
                    models: Vec::new(),
                    models_source: None,
                    model_choices: Vec::new(),
                    acp: None,
                }]
            })
        }

        fn start_turn<'a>(
            &'a self,
            _project: &'a Path,
            _engine: EngineKind,
            _req: TurnRequest,
        ) -> BoxFuture<'a, Result<DrivenTurn, TurnDriverError>> {
            Box::pin(async {
                let (tx, rx) = mpsc::channel(4);
                Ok(DrivenTurn {
                    events: rx,
                    interrupt: Arc::new(Open(tx)),
                })
            })
        }
    }

    fn start(session: SessionId) -> StartTurn {
        StartTurn {
            session,
            prompt: "hold".into(),
            mode: AgentMode::Build,
            engine: EngineKind::Claude,
            model: None,
            effort: None,
            attachments: Vec::new(),
            approves_plan: None,
            acp: None,
        }
    }

    fn busy(reply: &RepoReply) -> bool {
        matches!(reply.result, Err(RepoError::BusyProject))
    }

    #[tokio::test]
    async fn own_turn_does_not_block_own_repo_commit_but_another_session_does() {
        let base = std::env::current_exe()
            .expect("test exe")
            .parent()
            .expect("deps dir")
            .join(format!("forge-daemon-repo-actor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("project");
        std::fs::create_dir_all(&root).expect("project root");
        let data = forge_paths::DataDir::from_flag(&base.join("data")).expect("data");
        let store: Arc<dyn Store> = Arc::new(SqliteStore::open_in_memory().expect("store"));
        let hub = Arc::new(EventHub::new(Arc::clone(&store), 64));
        let fence = ProcessFence::for_data(&data).expect("fence");
        let scratch = data.tmp_dir().expect("tmp").join("git");
        let checkpointer =
            forge_git::Checkpointer::new(fence.clone(), scratch.clone()).expect("checkpointer");
        let turns = TurnService::new(
            Arc::clone(&store),
            hub,
            Arc::new(Hold),
            checkpointer,
            BusyCounter::new(),
        );
        let repo = RepoService::new(Repo::new(fence, scratch).expect("git"), turns.clone());
        let project: ProjectId = store.upsert_project(&root, "actor").expect("project").id;
        let own = store.create_session(project, "own").expect("own").id;
        let other = store.create_session(project, "other").expect("other").id;
        let commit = || RepoRequest::Commit {
            project,
            message: "agent commit".into(),
        };

        let own_turn = turns.start_turn(start(own)).await.expect("own turn");
        assert!(busy(&repo.handle(commit()).await), "no actor: busy");
        let mine = ACTOR.scope(Some(own), repo.handle(commit())).await;
        assert!(!busy(&mine), "own turn must not block: {mine:?}");
        let sibling = ACTOR.scope(Some(other), repo.handle(commit())).await;
        assert!(busy(&sibling), "another session's turn blocks");

        let other_turn = turns.start_turn(start(other)).await.expect("other turn");
        let blocked = ACTOR.scope(Some(own), repo.handle(commit())).await;
        assert!(busy(&blocked), "another session's turn blocks the actor");

        turns.interrupt_turn(own_turn).await;
        turns.interrupt_turn(other_turn).await;
        let _ = std::fs::remove_dir_all(&base);
    }
}
