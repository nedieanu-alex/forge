//! Coalescing queue for index jobs. One worker pops jobs globally; per project a Build
//! supersedes a waiting Sync and duplicates coalesce.

use std::collections::{HashMap, VecDeque};

use forge_core::ProjectId;

/// Work the single index worker can perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum JobKind {
    /// Incremental sync.
    Sync,
    /// Full build/rebuild; stronger than sync.
    Build,
}

/// One queued job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Job {
    /// Project being indexed.
    pub project: ProjectId,
    /// Job kind.
    pub kind: JobKind,
}

/// FIFO queue keyed by project. It is small and synchronous; async waking lives in the service.
#[derive(Debug, Default)]
pub struct JobQueue {
    fifo: VecDeque<Job>,
    queued: HashMap<ProjectId, JobKind>,
}

impl JobQueue {
    /// Queue work. Returns the effective queued kind and whether the queue changed.
    pub fn push(&mut self, project: ProjectId, kind: JobKind) -> (JobKind, bool) {
        match self.queued.get(&project).copied() {
            Some(existing) if existing >= kind => (existing, false),
            Some(JobKind::Sync) if kind == JobKind::Build => {
                self.queued.insert(project, JobKind::Build);
                if let Some(job) = self.fifo.iter_mut().find(|job| job.project == project) {
                    job.kind = JobKind::Build;
                }
                (JobKind::Build, true)
            }
            Some(existing) => (existing, false),
            None => {
                self.queued.insert(project, kind);
                self.fifo.push_back(Job { project, kind });
                (kind, true)
            }
        }
    }

    /// Pop the oldest job.
    pub fn pop(&mut self) -> Option<Job> {
        let job = self.fifo.pop_front()?;
        if self.queued.get(&job.project) == Some(&job.kind) {
            self.queued.remove(&job.project);
        }
        Some(job)
    }

    /// Remove queued work for a project. Running work is cancelled separately.
    pub fn remove_project(&mut self, project: ProjectId) {
        self.queued.remove(&project);
        self.fifo.retain(|job| job.project != project);
    }

    /// Queued kind for one project.
    pub fn queued(&self, project: ProjectId) -> Option<JobKind> {
        self.queued.get(&project).copied()
    }

    /// Number of queued jobs.
    pub fn len(&self) -> usize {
        self.fifo.len()
    }

    /// Whether nothing waits.
    pub fn is_empty(&self) -> bool {
        self.fifo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_supersedes_sync_and_duplicates_coalesce() {
        let mut queue = JobQueue::default();
        let project = ProjectId(1);
        assert_eq!(queue.push(project, JobKind::Sync), (JobKind::Sync, true));
        assert_eq!(queue.push(project, JobKind::Sync), (JobKind::Sync, false));
        assert_eq!(queue.push(project, JobKind::Build), (JobKind::Build, true));
        assert_eq!(queue.push(project, JobKind::Sync), (JobKind::Build, false));
        assert_eq!(queue.len(), 1);
        assert_eq!(
            queue.pop(),
            Some(Job {
                project,
                kind: JobKind::Build
            })
        );
        assert!(queue.pop().is_none());
    }
}
