//! Indexing service: the one owner of queueing, freshness, debounce, backend swaps and
//! derived per-project phase. Backends stay dumb; callers never sequence ensure/sync/explore.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use forge_core::index::{
    ExploreQuery, Explored, IndexError, IndexKind, IndexPhase, IndexView, RepoRoot,
};
use forge_core::{ProjectId, now_ms};

use crate::dirty::{Debounce, Fingerprint, fingerprint};
use crate::queue::{Job, JobKind, JobQueue};
use crate::{CancelToken, DiskState, Index, NoProgress};

/// Receives derived phase changes. Implementations publish them onto the daemon hub.
pub trait IndexEvents: Send + Sync {
    /// Emit one phase. Events are ordered by the service's emission order.
    fn emit<'a>(&'a self, project: ProjectId, phase: &'a IndexPhase) -> crate::BoxFuture<'a, ()>;
}

pub struct NoIndexEvents;

impl IndexEvents for NoIndexEvents {
    fn emit<'a>(&'a self, _project: ProjectId, _phase: &'a IndexPhase) -> crate::BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

/// A held object that marks daemon work as busy while an index job runs.
pub trait Held: Send + Sync {}
impl<T: Send + Sync> Held for T {}

/// Factory for daemon busy guards without making forge-index depend on forge-daemon.
pub trait Busy: Send + Sync {
    /// Hold one unit of busy work until the returned object drops.
    fn guard(&self) -> Box<dyn Held>;
}

#[derive(Debug, Clone)]
pub struct ServiceConfig {
    pub auto: bool,
    pub poll_interval: Duration,
    /// Quiet period before a dirty project syncs.
    pub debounce_quiet: Duration,
    /// Maximum delay after the first change.
    pub debounce_cap: Duration,
    /// How long explore waits for a freshness sync.
    pub explore_sync_bound: Duration,
}

impl Default for ServiceConfig {
    fn default() -> Self {
        ServiceConfig {
            auto: true,
            poll_interval: Duration::from_secs(2),
            debounce_quiet: Duration::from_secs(2),
            debounce_cap: Duration::from_secs(30),
            explore_sync_bound: Duration::from_secs(5),
        }
    }
}

#[derive(Debug)]
struct Entry {
    root: RepoRoot,
    baseline: Option<Fingerprint>,
    debounce: Debounce,
    dirty_since_ms: Option<i64>,
    failed: Option<String>,
    disk: Option<DiskState>,
    running: Option<JobKind>,
    cancel: Option<CancelToken>,
    last_success_ms: Option<i64>,
    last_phase: Option<IndexPhase>,
}

impl Entry {
    fn new(root: RepoRoot, config: &ServiceConfig) -> Self {
        Entry {
            root,
            baseline: None,
            debounce: Debounce::new(config.debounce_quiet, config.debounce_cap),
            dirty_since_ms: None,
            failed: None,
            disk: None,
            running: None,
            cancel: None,
            last_success_ms: None,
            last_phase: None,
        }
    }
}

struct Inner {
    backend: RwLock<Arc<dyn Index>>,
    entries: Mutex<HashMap<ProjectId, Entry>>,
    queue: Mutex<JobQueue>,
    wake: tokio::sync::Notify,
    shutdown: AtomicBool,
    auto: AtomicBool,
    events: Arc<dyn IndexEvents>,
    busy: Option<Arc<dyn Busy>>,
    config: ServiceConfig,
    job_lock: tokio::sync::Mutex<()>,
}

/// Cloneable service handle. Construction starts one worker and one polling task on the
/// current tokio runtime.
#[derive(Clone)]
pub struct IndexService {
    inner: Arc<Inner>,
}

impl IndexService {
    /// Start the service. `backend` is normally `NoIndex` until an install is recorded.
    pub fn new(
        backend: Arc<dyn Index>,
        events: Arc<dyn IndexEvents>,
        busy: Option<Arc<dyn Busy>>,
        config: ServiceConfig,
    ) -> Self {
        let auto = config.auto;
        let inner = Arc::new(Inner {
            backend: RwLock::new(backend),
            entries: Mutex::new(HashMap::new()),
            queue: Mutex::new(JobQueue::default()),
            wake: tokio::sync::Notify::new(),
            shutdown: AtomicBool::new(false),
            auto: AtomicBool::new(auto),
            events,
            busy,
            config,
            job_lock: tokio::sync::Mutex::new(()),
        });
        {
            let worker_inner = Arc::clone(&inner);
            tokio::spawn(async move { worker(worker_inner).await });
        }
        {
            let poll_inner = Arc::clone(&inner);
            tokio::spawn(async move { poller(poll_inner).await });
        }
        IndexService { inner }
    }

    pub fn auto(&self) -> bool {
        self.inner.auto.load(Ordering::SeqCst)
    }

    /// Change automatic indexing and re-emit phases.
    pub async fn set_auto(&self, auto: bool) {
        self.inner.auto.store(auto, Ordering::SeqCst);
        let projects = self.projects();
        for project in projects {
            self.emit_phase(project).await;
        }
    }

    /// Register an opened project and converge its index if automatic indexing is on.
    pub async fn ensure(&self, project: ProjectId, root: RepoRoot) -> Result<(), IndexError> {
        let kind = self.backend_kind();
        {
            let mut entries = lock(&self.inner.entries)?;
            entries
                .entry(project)
                .or_insert_with(|| Entry::new(root.clone(), &self.inner.config))
                .root = root.clone();
        }
        if kind != IndexKind::None {
            let _ = crate::gitignore::ensure(&root)?;
        }
        let state = self.backend().status(&root).await?;
        let needs_baseline = lock(&self.inner.entries)?
            .get(&project)
            .is_some_and(|entry| entry.baseline.is_none());
        let baseline = if needs_baseline {
            fingerprint_blocking(root.path().to_path_buf()).await
        } else {
            None
        };
        {
            let mut entries = lock(&self.inner.entries)?;
            if let Some(entry) = entries.get_mut(&project) {
                entry.disk = Some(state.clone());
                if entry.baseline.is_none() {
                    entry.baseline = baseline;
                }
            }
        }
        if self.auto() && kind != IndexKind::None {
            match state {
                DiskState::Absent | DiskState::Invalid { .. } => {
                    self.enqueue(project, JobKind::Build)?
                }
                DiskState::Present { .. } => self.enqueue(project, JobKind::Sync)?,
            }
        }
        self.emit_phase(project).await;
        Ok(())
    }

    /// Explicit refresh. This works even when automatic indexing is off.
    pub async fn refresh(&self, project: ProjectId, full: bool) -> Result<(), IndexError> {
        if !lock(&self.inner.entries)?.contains_key(&project) {
            return Err(IndexError::Refused("project has not been opened".into()));
        }
        self.enqueue(project, if full { JobKind::Build } else { JobKind::Sync })?;
        self.emit_phase(project).await;
        Ok(())
    }

    /// Replace the backend after install and reconcile every already-open project.
    pub async fn set_backend(&self, backend: Arc<dyn Index>) -> Result<(), IndexError> {
        *self
            .inner
            .backend
            .write()
            .map_err(|_| IndexError::Backend("backend lock poisoned".into()))? = backend;
        let projects = self.projects();
        for project in projects {
            let root = lock(&self.inner.entries)?
                .get(&project)
                .map(|entry| entry.root.clone());
            if let Some(root) = root {
                self.ensure(project, root).await?;
            }
        }
        Ok(())
    }

    pub fn view(&self) -> IndexView {
        let backend = self.backend();
        let kind = backend.kind();
        let auto = self.auto();
        let projects = self
            .inner
            .entries
            .lock()
            .map(|entries| {
                entries
                    .iter()
                    .map(|(project, entry)| {
                        (*project, derive_phase_for(&self.inner, *project, entry))
                    })
                    .collect()
            })
            .unwrap_or_default();
        IndexView {
            backend: kind,
            version: None,
            auto,
            projects,
        }
    }

    /// Explore one project's index, synchronizing first when cheap enough.
    pub async fn explore(
        &self,
        project: ProjectId,
        query: &ExploreQuery,
    ) -> Result<Explored, IndexError> {
        let backend = self.backend();
        if backend.kind() == IndexKind::None {
            return Err(IndexError::NotInstalled);
        }
        let (root, building, dirty) = {
            let entries = lock(&self.inner.entries)?;
            let entry = entries
                .get(&project)
                .ok_or_else(|| IndexError::Refused("project has not been opened".into()))?;
            (
                entry.root.clone(),
                entry.running == Some(JobKind::Build)
                    || lock(&self.inner.queue)?.queued(project) == Some(JobKind::Build),
                entry.dirty_since_ms.is_some(),
            )
        };
        if building {
            return Err(IndexError::Building);
        }
        let mut stale = false;
        if dirty {
            let running = {
                let entries = lock(&self.inner.entries)?;
                entries.get(&project).and_then(|entry| entry.running)
            };
            if running.is_none() {
                let token = CancelToken::new();
                let sync = self.perform_job(project, root.clone(), JobKind::Sync, token.clone());
                if tokio::time::timeout(self.inner.config.explore_sync_bound, sync)
                    .await
                    .is_err()
                {
                    token.cancel();
                    stale = true;
                }
            } else {
                stale = true;
            }
        }
        let mut answer = backend.explore(&root, query).await?;
        answer.stale = answer.stale || stale;
        Ok(answer)
    }

    /// Mark a project dirty from an external change signal.
    pub async fn mark_dirty(&self, project: ProjectId) -> Result<(), IndexError> {
        let now = Instant::now();
        let mut should_queue = false;
        {
            let mut entries = lock(&self.inner.entries)?;
            if let Some(entry) = entries.get_mut(&project) {
                entry.dirty_since_ms.get_or_insert(now_ms());
                entry.debounce.changed(now);
                should_queue = entry.debounce.due(now);
                if should_queue {
                    entry.debounce.clear();
                }
            }
        }
        if should_queue && self.auto() {
            self.enqueue(project, JobKind::Sync)?;
        }
        self.emit_phase(project).await;
        Ok(())
    }

    /// A turn ended; reconcile every open project.
    pub async fn note_turn_end(&self) -> Result<(), IndexError> {
        if !self.auto() || self.backend_kind() == IndexKind::None {
            return Ok(());
        }
        for project in self.projects() {
            {
                let mut entries = lock(&self.inner.entries)?;
                if let Some(entry) = entries.get_mut(&project) {
                    entry.dirty_since_ms.get_or_insert(now_ms());
                }
            }
            self.enqueue(project, JobKind::Sync)?;
            self.emit_phase(project).await;
        }
        Ok(())
    }

    /// Close a project: remove queued work and cooperatively cancel running work.
    pub async fn close_project(&self, project: ProjectId) -> Result<(), IndexError> {
        let token = {
            let mut entries = lock(&self.inner.entries)?;
            entries.remove(&project).and_then(|entry| entry.cancel)
        };
        lock(&self.inner.queue)?.remove_project(project);
        if let Some(token) = token {
            token.cancel();
        }
        self.inner.wake.notify_one();
        Ok(())
    }

    /// Shutdown the service and cooperatively cancel running work. Repeated calls are no-ops.
    pub async fn shutdown(&self) {
        self.inner.shutdown.store(true, Ordering::SeqCst);
        if let Ok(mut entries) = self.inner.entries.lock() {
            for entry in entries.values_mut() {
                if let Some(token) = &entry.cancel {
                    token.cancel();
                }
            }
        }
        self.inner.wake.notify_waiters();
    }

    fn projects(&self) -> Vec<ProjectId> {
        self.inner
            .entries
            .lock()
            .map(|entries| entries.keys().copied().collect())
            .unwrap_or_default()
    }

    fn backend(&self) -> Arc<dyn Index> {
        self.inner
            .backend
            .read()
            .map(|backend| Arc::clone(&backend))
            .unwrap_or_else(|_| Arc::new(crate::NoIndex))
    }

    fn backend_kind(&self) -> IndexKind {
        self.backend().kind()
    }

    fn enqueue(&self, project: ProjectId, kind: JobKind) -> Result<(), IndexError> {
        let changed = lock(&self.inner.queue)?.push(project, kind).1;
        if changed {
            self.inner.wake.notify_one();
        }
        Ok(())
    }

    async fn emit_phase(&self, project: ProjectId) {
        let phase = {
            let entries = match self.inner.entries.lock() {
                Ok(entries) => entries,
                Err(_) => return,
            };
            entries
                .get(&project)
                .map(|entry| derive_phase_for(&self.inner, project, entry))
        };
        let Some(phase) = phase else { return };
        let changed = {
            let mut entries = match self.inner.entries.lock() {
                Ok(entries) => entries,
                Err(_) => return,
            };
            let Some(entry) = entries.get_mut(&project) else {
                return;
            };
            if entry.last_phase.as_ref() == Some(&phase) {
                false
            } else {
                entry.last_phase = Some(phase.clone());
                true
            }
        };
        if changed {
            self.inner.events.emit(project, &phase).await;
        }
    }

    async fn perform_job(
        &self,
        project: ProjectId,
        root: RepoRoot,
        kind: JobKind,
        token: CancelToken,
    ) -> Result<(), IndexError> {
        let _one_job = self.inner.job_lock.lock().await;
        {
            let mut entries = lock(&self.inner.entries)?;
            if let Some(entry) = entries.get_mut(&project) {
                entry.running = Some(kind);
                entry.cancel = Some(token.clone());
            }
        }
        self.emit_phase(project).await;
        let _busy = self.inner.busy.as_ref().map(|busy| busy.guard());
        let backend = self.backend();
        let progress = NoProgress;
        let result = match kind {
            JobKind::Build => backend
                .build(&root, &progress, &token)
                .await
                .map(|stats| (stats.files, stats.symbols)),
            JobKind::Sync => backend
                .sync(&root, &token)
                .await
                .map(|stats| (stats.files, stats.symbols)),
        };
        let new_baseline = if result.is_ok() {
            fingerprint_blocking(root.path().to_path_buf()).await
        } else {
            None
        };
        {
            let mut entries = lock(&self.inner.entries)?;
            if let Some(entry) = entries.get_mut(&project) {
                entry.running = None;
                entry.cancel = None;
                match result {
                    Ok((files, symbols)) => {
                        entry.disk = Some(DiskState::Present { files, symbols });
                        entry.failed = None;
                        entry.dirty_since_ms = None;
                        entry.debounce.clear();
                        entry.baseline = new_baseline;
                        entry.last_success_ms = Some(now_ms());
                    }
                    Err(ref err) => {
                        entry.failed = Some(err.to_string());
                    }
                }
            }
        }
        self.emit_phase(project).await;
        result.map(|_| ())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, IndexError> {
    mutex
        .lock()
        .map_err(|_| IndexError::Backend("index service lock poisoned".into()))
}

fn derive_phase_for(inner: &Inner, project: ProjectId, entry: &Entry) -> IndexPhase {
    let queued = inner
        .queue
        .lock()
        .ok()
        .and_then(|queue| queue.queued(project));
    derive_phase(
        inner
            .backend
            .read()
            .map(|backend| backend.kind())
            .unwrap_or(IndexKind::None),
        inner.auto.load(Ordering::SeqCst),
        entry.disk.as_ref(),
        queued,
        entry.running,
        entry.dirty_since_ms,
        entry.failed.as_deref(),
        entry.last_success_ms,
    )
}

/// Pure phase derivation, table-tested and shared by service and tests.
#[allow(clippy::too_many_arguments)]
pub fn derive_phase(
    backend: IndexKind,
    auto: bool,
    disk: Option<&DiskState>,
    queued: Option<JobKind>,
    running: Option<JobKind>,
    dirty_since_ms: Option<i64>,
    failed: Option<&str>,
    last_success_ms: Option<i64>,
) -> IndexPhase {
    if backend == IndexKind::None {
        return IndexPhase::NotInstalled;
    }
    match running {
        Some(JobKind::Build) => return IndexPhase::Building { pct: None },
        Some(JobKind::Sync) => {
            let files = match disk {
                Some(DiskState::Present { files, .. }) => *files,
                _ => 0,
            };
            return IndexPhase::Syncing { files };
        }
        None => {}
    }
    if queued.is_some() {
        return IndexPhase::Queued;
    }
    if let Some(message) = failed {
        return IndexPhase::Failed {
            message: message.into(),
        };
    }
    if let Some(since_ms) = dirty_since_ms {
        return IndexPhase::Stale { since_ms };
    }
    if !auto {
        return IndexPhase::Off;
    }
    match disk {
        Some(DiskState::Present { files, symbols }) => IndexPhase::Ready {
            files: *files,
            symbols: *symbols,
            synced_ms: last_success_ms.unwrap_or(0),
        },
        _ => IndexPhase::Queued,
    }
}

async fn worker(inner: Arc<Inner>) {
    loop {
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        let job = inner.queue.lock().ok().and_then(|mut queue| queue.pop());
        let Some(Job { project, kind }) = job else {
            tokio::select! {
                () = inner.wake.notified() => {}
                () = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
            continue;
        };
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        let root = inner
            .entries
            .lock()
            .ok()
            .and_then(|entries| entries.get(&project).map(|entry| entry.root.clone()));
        if let Some(root) = root {
            let service = IndexService {
                inner: Arc::clone(&inner),
            };
            let _ = service
                .perform_job(project, root, kind, CancelToken::new())
                .await;
        }
    }
}

/// The fingerprint walk is blocking file IO: run it on a blocking thread, never on the runtime.
async fn fingerprint_blocking(root: std::path::PathBuf) -> Option<Fingerprint> {
    tokio::task::spawn_blocking(move || fingerprint(&root).ok())
        .await
        .ok()
        .flatten()
}

async fn poller(inner: Arc<Inner>) {
    let mut interval = tokio::time::interval(inner.config.poll_interval);
    loop {
        interval.tick().await;
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        if !inner.auto.load(Ordering::SeqCst)
            || inner
                .backend
                .read()
                .map(|backend| backend.kind())
                .unwrap_or(IndexKind::None)
                == IndexKind::None
        {
            continue;
        }
        let scan: Vec<(ProjectId, RepoRoot, Option<Fingerprint>)> = inner
            .entries
            .lock()
            .map(|entries| {
                entries
                    .iter()
                    .map(|(project, entry)| (*project, entry.root.clone(), entry.baseline))
                    .collect()
            })
            .unwrap_or_default();
        for (project, root, baseline) in scan {
            let Some(current) = fingerprint_blocking(root.path().to_path_buf()).await else {
                continue;
            };
            if Some(current) == baseline {
                continue;
            }
            let service = IndexService {
                inner: Arc::clone(&inner),
            };
            let _ = service.mark_dirty(project).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FakeIndex;
    use std::sync::Mutex as StdMutex;

    #[derive(Default)]
    struct Events {
        phases: StdMutex<Vec<(ProjectId, IndexPhase)>>,
    }

    impl IndexEvents for Events {
        fn emit<'a>(
            &'a self,
            project: ProjectId,
            phase: &'a IndexPhase,
        ) -> crate::BoxFuture<'a, ()> {
            Box::pin(async move {
                self.phases
                    .lock()
                    .expect("events")
                    .push((project, phase.clone()));
            })
        }
    }

    fn config() -> ServiceConfig {
        ServiceConfig {
            auto: true,
            poll_interval: Duration::from_millis(10),
            debounce_quiet: Duration::from_millis(20),
            debounce_cap: Duration::from_secs(1),
            explore_sync_bound: Duration::from_secs(1),
        }
    }

    async fn wait_for(mut predicate: impl FnMut() -> bool) {
        for _ in 0..200 {
            if predicate() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("condition did not become true");
    }

    #[test]
    fn derive_phase_table() {
        let ready = DiskState::Present {
            files: 2,
            symbols: 3,
        };
        assert_eq!(
            derive_phase(IndexKind::None, true, None, None, None, None, None, None),
            IndexPhase::NotInstalled
        );
        assert_eq!(
            derive_phase(
                IndexKind::CodeGraph,
                false,
                Some(&ready),
                None,
                None,
                None,
                None,
                Some(4)
            ),
            IndexPhase::Off
        );
        assert_eq!(
            derive_phase(
                IndexKind::CodeGraph,
                true,
                Some(&ready),
                None,
                None,
                None,
                None,
                Some(4)
            ),
            IndexPhase::Ready {
                files: 2,
                symbols: 3,
                synced_ms: 4
            }
        );
        assert_eq!(
            derive_phase(
                IndexKind::CodeGraph,
                true,
                Some(&ready),
                None,
                None,
                Some(9),
                None,
                Some(4)
            ),
            IndexPhase::Stale { since_ms: 9 }
        );
        assert_eq!(
            derive_phase(
                IndexKind::CodeGraph,
                true,
                Some(&ready),
                Some(JobKind::Sync),
                None,
                None,
                None,
                Some(4)
            ),
            IndexPhase::Queued
        );
        assert_eq!(
            derive_phase(
                IndexKind::CodeGraph,
                true,
                Some(&ready),
                None,
                Some(JobKind::Build),
                None,
                None,
                Some(4)
            ),
            IndexPhase::Building { pct: None }
        );
        assert_eq!(
            derive_phase(
                IndexKind::CodeGraph,
                true,
                Some(&ready),
                None,
                Some(JobKind::Sync),
                None,
                None,
                Some(4)
            ),
            IndexPhase::Syncing { files: 2 }
        );
        assert_eq!(
            derive_phase(
                IndexKind::CodeGraph,
                true,
                Some(&ready),
                None,
                None,
                None,
                Some("bad"),
                Some(4)
            ),
            IndexPhase::Failed {
                message: "bad".into()
            }
        );
    }

    #[tokio::test]
    async fn index_stays_synced_after_edit() {
        let temp = tempfile::tempdir().expect("temp");
        std::fs::write(temp.path().join("main.rs"), "fn before_edit() {}\n").expect("write");
        let root = RepoRoot::new(temp.path()).expect("root");
        let service = IndexService::new(
            Arc::new(FakeIndex::new()),
            Arc::new(Events::default()),
            None,
            config(),
        );
        let project = ProjectId(1);
        service.ensure(project, root.clone()).await.expect("ensure");
        wait_for(|| {
            service
                .view()
                .projects
                .iter()
                .any(|(_, phase)| matches!(phase, IndexPhase::Ready { .. }))
        })
        .await;
        std::fs::write(
            temp.path().join("main.rs"),
            "fn after_edit_with_a_longer_name() {}\n",
        )
        .expect("write");
        let query = ExploreQuery::new("after_edit_with_a_longer_name").expect("query");
        let mut answer = String::new();
        for _ in 0..200 {
            answer = service
                .explore(project, &query)
                .await
                .expect("explore")
                .text;
            if answer.contains("after_edit_with_a_longer_name") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(answer.contains("after_edit_with_a_longer_name"), "{answer}");
        service.shutdown().await;
    }

    #[tokio::test]
    async fn no_codegraph_means_off_and_no_download() {
        let service = IndexService::new(
            Arc::new(crate::NoIndex),
            Arc::new(Events::default()),
            None,
            config(),
        );
        assert_eq!(service.view().backend, IndexKind::None);
        let temp = tempfile::tempdir().expect("temp");
        let root = RepoRoot::new(temp.path()).expect("root");
        service.ensure(ProjectId(1), root).await.expect("ensure");
        assert!(matches!(
            service.view().projects[0].1,
            IndexPhase::NotInstalled
        ));
        service.shutdown().await;
    }

    #[tokio::test]
    async fn sync_after_turn_end() {
        let temp = tempfile::tempdir().expect("temp");
        std::fs::write(temp.path().join("main.rs"), "fn one() {}\n").expect("write");
        let root = RepoRoot::new(temp.path()).expect("root");
        let service = IndexService::new(
            Arc::new(FakeIndex::new()),
            Arc::new(Events::default()),
            None,
            config(),
        );
        let project = ProjectId(1);
        service.ensure(project, root).await.expect("ensure");
        wait_for(|| {
            service
                .view()
                .projects
                .iter()
                .any(|(_, p)| matches!(p, IndexPhase::Ready { .. }))
        })
        .await;
        std::fs::write(temp.path().join("main.rs"), "fn two_much_longer() {}\n").expect("write");
        service.note_turn_end().await.expect("turn end");
        let query = ExploreQuery::new("two_much_longer").expect("query");
        let mut answer = String::new();
        for _ in 0..200 {
            answer = service
                .explore(project, &query)
                .await
                .expect("explore")
                .text;
            if answer.contains("two_much_longer") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(answer.contains("two_much_longer"), "{answer}");
        service.shutdown().await;
    }

    #[tokio::test]
    async fn explore_routes_to_backend() {
        let temp = tempfile::tempdir().expect("temp");
        std::fs::write(temp.path().join("main.rs"), "fn routed_symbol() {}\n").expect("write");
        let root = RepoRoot::new(temp.path()).expect("root");
        let service = IndexService::new(
            Arc::new(FakeIndex::new()),
            Arc::new(Events::default()),
            None,
            config(),
        );
        let project = ProjectId(1);
        service.ensure(project, root).await.expect("ensure");
        wait_for(|| {
            service
                .view()
                .projects
                .iter()
                .any(|(_, p)| matches!(p, IndexPhase::Ready { .. }))
        })
        .await;
        let answer = service
            .explore(project, &ExploreQuery::new("routed_symbol").expect("query"))
            .await
            .expect("explore");
        assert!(answer.text.contains("routed_symbol"));
        service.shutdown().await;
    }

    struct BlockingIndex {
        started: Arc<std::sync::atomic::AtomicBool>,
        cancelled: Arc<std::sync::atomic::AtomicBool>,
    }

    impl Index for BlockingIndex {
        fn kind(&self) -> IndexKind {
            IndexKind::CodeGraph
        }

        fn explore_tool(&self) -> forge_core::index::ExploreTool {
            forge_core::index::ExploreTool {
                name: "blocking".into(),
                description: "blocking test backend".into(),
            }
        }

        fn status<'a>(
            &'a self,
            _root: &'a RepoRoot,
        ) -> crate::BoxFuture<'a, Result<DiskState, IndexError>> {
            Box::pin(async { Ok(DiskState::Absent) })
        }

        fn build<'a>(
            &'a self,
            _root: &'a RepoRoot,
            _progress: &'a dyn crate::Progress,
            cancel: &'a CancelToken,
        ) -> crate::BoxFuture<'a, Result<crate::BuildStats, IndexError>> {
            Box::pin(async move {
                self.started.store(true, Ordering::SeqCst);
                while !cancel.is_cancelled() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                self.cancelled.store(true, Ordering::SeqCst);
                Err(IndexError::Refused("cancelled".into()))
            })
        }

        fn sync<'a>(
            &'a self,
            _root: &'a RepoRoot,
            _cancel: &'a CancelToken,
        ) -> crate::BoxFuture<'a, Result<crate::SyncStats, IndexError>> {
            Box::pin(async { Err(IndexError::NotInstalled) })
        }

        fn explore<'a>(
            &'a self,
            _root: &'a RepoRoot,
            _query: &'a ExploreQuery,
        ) -> crate::BoxFuture<'a, Result<Explored, IndexError>> {
            Box::pin(async { Err(IndexError::NotInstalled) })
        }
    }

    #[tokio::test]
    async fn shutdown_cancels_job() {
        let temp = tempfile::tempdir().expect("temp");
        let root = RepoRoot::new(temp.path()).expect("root");
        let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let backend = Arc::new(BlockingIndex {
            started: started.clone(),
            cancelled: cancelled.clone(),
        });
        let service = IndexService::new(backend, Arc::new(Events::default()), None, config());
        service.ensure(ProjectId(1), root).await.expect("ensure");
        wait_for(|| started.load(Ordering::SeqCst)).await;
        service.shutdown().await;
        wait_for(|| cancelled.load(Ordering::SeqCst)).await;
    }

    struct CountingIndex {
        active: Arc<std::sync::atomic::AtomicUsize>,
        max_active: Arc<std::sync::atomic::AtomicUsize>,
        completed: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Index for CountingIndex {
        fn kind(&self) -> IndexKind {
            IndexKind::CodeGraph
        }

        fn explore_tool(&self) -> forge_core::index::ExploreTool {
            forge_core::index::ExploreTool {
                name: "counting".into(),
                description: "counting test backend".into(),
            }
        }

        fn status<'a>(
            &'a self,
            _root: &'a RepoRoot,
        ) -> crate::BoxFuture<'a, Result<DiskState, IndexError>> {
            Box::pin(async { Ok(DiskState::Absent) })
        }

        fn build<'a>(
            &'a self,
            _root: &'a RepoRoot,
            _progress: &'a dyn crate::Progress,
            _cancel: &'a CancelToken,
        ) -> crate::BoxFuture<'a, Result<crate::BuildStats, IndexError>> {
            Box::pin(async move {
                let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_active.fetch_max(active, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(20)).await;
                self.active.fetch_sub(1, Ordering::SeqCst);
                self.completed.fetch_add(1, Ordering::SeqCst);
                Ok(crate::BuildStats {
                    files: 1,
                    symbols: 1,
                })
            })
        }

        fn sync<'a>(
            &'a self,
            _root: &'a RepoRoot,
            _cancel: &'a CancelToken,
        ) -> crate::BoxFuture<'a, Result<crate::SyncStats, IndexError>> {
            Box::pin(async {
                Ok(crate::SyncStats {
                    files: 1,
                    symbols: 1,
                    changed: false,
                })
            })
        }

        fn explore<'a>(
            &'a self,
            _root: &'a RepoRoot,
            _query: &'a ExploreQuery,
        ) -> crate::BoxFuture<'a, Result<Explored, IndexError>> {
            Box::pin(async { Ok(Explored::new("", false)) })
        }
    }

    #[tokio::test]
    async fn one_job_at_a_time() {
        let active = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let max_active = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let completed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let backend = Arc::new(CountingIndex {
            active,
            max_active: max_active.clone(),
            completed: completed.clone(),
        });
        let service = IndexService::new(backend, Arc::new(Events::default()), None, config());
        let mut keep = Vec::new();
        for n in 1..=2 {
            let temp = tempfile::tempdir().expect("temp");
            let root = RepoRoot::new(temp.path()).expect("root");
            keep.push(temp);
            service.ensure(ProjectId(n), root).await.expect("ensure");
        }
        wait_for(|| completed.load(Ordering::SeqCst) == 2).await;
        assert_eq!(max_active.load(Ordering::SeqCst), 1);
        service.shutdown().await;
    }
}
