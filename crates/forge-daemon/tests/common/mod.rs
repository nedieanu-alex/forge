#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

pub mod harness;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use forge_core::agent::{SessionPatch, SessionRow, StartTurn, TurnCompletion, TurnId, TurnRow};
use forge_core::engine::{EngineKind, ResumeToken};
use forge_core::{
    Event, EventSeq, NewEvent, Project, ProjectId, Session, SessionId, Topic, UnixMs,
};
use forge_daemon::client::{Client, ClientError};
use forge_daemon::{DaemonConfig, DaemonError, serve};
use forge_paths::DataDir;
use forge_store::{Store, StoreError};
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

#[derive(Default)]
pub struct MemStore {
    events: Mutex<Vec<Event>>,
    kv: Mutex<std::collections::BTreeMap<String, String>>,
}

impl Store for MemStore {
    fn schema_version(&self) -> Result<u32, StoreError> {
        Ok(2)
    }

    fn append_event(&self, event: &NewEvent, at_ms: UnixMs) -> Result<Event, StoreError> {
        let mut events = self.events.lock().map_err(|_| StoreError::Poisoned)?;
        let stored = Event {
            seq: EventSeq(events.len() as u64 + 1),
            at_ms,
            topic: event.topic.clone(),
            kind: event.kind.clone(),
            payload: event.payload.clone(),
        };
        events.push(stored.clone());
        Ok(stored)
    }

    fn events_after(
        &self,
        after: Option<EventSeq>,
        topic: Option<&Topic>,
        limit: usize,
    ) -> Result<Vec<Event>, StoreError> {
        let events = self.events.lock().map_err(|_| StoreError::Poisoned)?;
        Ok(events
            .iter()
            .filter(|e| after.is_none_or(|a| e.seq > a))
            .filter(|e| topic.is_none_or(|t| *t == e.topic))
            .take(limit)
            .cloned()
            .collect())
    }

    fn last_event_seq(&self) -> Result<Option<EventSeq>, StoreError> {
        let events = self.events.lock().map_err(|_| StoreError::Poisoned)?;
        Ok(events.last().map(|e| e.seq))
    }

    fn upsert_project(&self, _root: &Path, _name: &str) -> Result<Project, StoreError> {
        Err(StoreError::NotFound("project"))
    }

    fn projects(&self) -> Result<Vec<Project>, StoreError> {
        Ok(Vec::new())
    }

    fn create_session(&self, _project: ProjectId, _title: &str) -> Result<Session, StoreError> {
        Err(StoreError::NotFound("project"))
    }

    fn sessions(&self, _project: ProjectId) -> Result<Vec<Session>, StoreError> {
        Ok(Vec::new())
    }

    fn session_row(&self, _session: SessionId) -> Result<SessionRow, StoreError> {
        Err(StoreError::NotFound("session"))
    }

    fn session_rows(&self, _project: ProjectId) -> Result<Vec<SessionRow>, StoreError> {
        Ok(Vec::new())
    }

    fn begin_turn(&self, _start: &StartTurn, _started_ms: UnixMs) -> Result<TurnRow, StoreError> {
        Err(StoreError::NotFound("session"))
    }

    fn end_turn(&self, _turn: TurnId, _completion: &TurnCompletion) -> Result<TurnRow, StoreError> {
        Err(StoreError::NotFound("turn"))
    }

    fn turns(&self, _session: SessionId) -> Result<Vec<TurnRow>, StoreError> {
        Ok(Vec::new())
    }

    fn open_turns(&self) -> Result<Vec<TurnRow>, StoreError> {
        Ok(Vec::new())
    }

    fn last_resume_token(
        &self,
        _session: SessionId,
        _engine: EngineKind,
        _agent: Option<&forge_core::acp::AgentId>,
    ) -> Result<Option<ResumeToken>, StoreError> {
        Ok(None)
    }

    fn update_session(
        &self,
        _session: SessionId,
        _patch: &SessionPatch,
    ) -> Result<SessionRow, StoreError> {
        Err(StoreError::NotFound("session"))
    }

    fn delete_session(&self, _session: SessionId) -> Result<(), StoreError> {
        Err(StoreError::NotFound("session"))
    }

    fn create_head(
        &self,
        _head: &forge_core::hydra::NewHead,
    ) -> Result<forge_core::hydra::HeadRecord, StoreError> {
        Err(StoreError::NotFound("head"))
    }

    fn heads(&self, _lead: SessionId) -> Result<Vec<forge_core::hydra::HeadRecord>, StoreError> {
        Ok(Vec::new())
    }

    fn head(
        &self,
        _head: forge_core::hydra::HeadId,
    ) -> Result<forge_core::hydra::HeadRecord, StoreError> {
        Err(StoreError::NotFound("head"))
    }

    fn update_head(
        &self,
        _head: forge_core::hydra::HeadId,
        _patch: &forge_core::hydra::HeadPatch,
    ) -> Result<forge_core::hydra::HeadRecord, StoreError> {
        Err(StoreError::NotFound("head"))
    }

    fn add_notice(
        &self,
        _notice: &forge_core::hydra::NewNotice,
    ) -> Result<forge_core::hydra::Notice, StoreError> {
        Err(StoreError::NotFound("session"))
    }

    fn undelivered_notices(
        &self,
        _lead: SessionId,
    ) -> Result<Vec<forge_core::hydra::Notice>, StoreError> {
        Ok(Vec::new())
    }

    fn mark_delivered(
        &self,
        _ids: &[forge_core::hydra::NoticeId],
        _delivered_ms: UnixMs,
    ) -> Result<(), StoreError> {
        Ok(())
    }

    fn kv_get(&self, key: &str) -> Result<Option<String>, StoreError> {
        let kv = self.kv.lock().map_err(|_| StoreError::Poisoned)?;
        Ok(kv.get(key).cloned())
    }

    fn kv_set(&self, key: &str, value: &str) -> Result<(), StoreError> {
        let mut kv = self.kv.lock().map_err(|_| StoreError::Poisoned)?;
        kv.insert(key.to_owned(), value.to_owned());
        Ok(())
    }
}

pub fn new_event(kind: &str, n: u64) -> NewEvent {
    NewEvent {
        topic: Topic::daemon(),
        kind: kind.to_owned(),
        payload: serde_json::json!({ "n": n }),
    }
}

/// The test scratch root required by the workspace rules (`G:\Forge\.tmp` on Windows).
pub fn scratch_base() -> PathBuf {
    #[cfg(windows)]
    let root = PathBuf::from(r"G:\Forge\.tmp").join("forge-tests");
    #[cfg(not(windows))]
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("forge-tests");
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// A fresh, empty data folder under the workspace scratch dir.
pub fn data_dir(name: &str) -> DataDir {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let root = scratch_base().join(format!("d-{name}-{}-{id}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    DataDir::from_flag(&root).unwrap()
}

/// A config with short timeouts and no idle exit.
pub fn config(data: &DataDir) -> DaemonConfig {
    let mut config = DaemonConfig::new(data.clone());
    config.hello_timeout = Duration::from_millis(500);
    config.idle_exit = None;
    config
}

pub struct Running {
    pub data: DataDir,
    pub task: JoinHandle<Result<(), DaemonError>>,
    stop: Option<oneshot::Sender<()>>,
}

impl Running {
    pub async fn stop(mut self) -> Result<(), DaemonError> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        self.task.await.unwrap()
    }
}

/// Start `serve` in the background and wait until a client can connect.
pub async fn start(config: DaemonConfig, store: Arc<dyn Store>) -> Running {
    let data = config.data.clone();
    let (stop, stop_rx) = oneshot::channel::<()>();
    let task = tokio::spawn(serve(config, store, async move {
        let _ = stop_rx.await;
    }));
    wait_ready(&data).await;
    Running {
        data,
        task,
        stop: Some(stop),
    }
}

pub async fn wait_ready(data: &DataDir) {
    for _ in 0..200 {
        match Client::connect(data, "ready-probe").await {
            Ok(_) => return,
            Err(ClientError::NotRunning) => tokio::time::sleep(Duration::from_millis(25)).await,
            Err(err) => panic!("daemon not ready: {err}"),
        }
    }
    panic!("daemon never became ready");
}
