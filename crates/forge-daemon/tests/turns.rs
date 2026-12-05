#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{config, data_dir, scratch_base, start};
use forge_core::agent::{
    AgentMode, SessionPatch, SessionRow, SessionSettings, StartTurn, TurnCompletion, TurnId,
    TurnRow,
};
use forge_core::browser::BrowserAccess;
use forge_core::engine::{
    Capabilities, EngineEvent, EngineKind, EngineSessionId, ResumeToken, TokenUsage, TurnEnd,
};
use forge_core::hydra::{McpScope, RecipeId};
use forge_core::ipc::{EngineInfo, IpcErrorCode};
use forge_core::ipc_repo::{RepoError, RepoRequest, StageOp};
use forge_core::{
    Event, EventSeq, NewEvent, Project, ProjectId, Session, SessionId, Topic, UnixMs,
};
use forge_daemon::BusyCounter;
use forge_daemon::client::{Client, ClientError};
use forge_daemon::turns::{DrivenTurn, TurnDriver, TurnDriverError, TurnInterrupt};
use forge_engines::backend::{BoxFuture, Effort, TurnMode, TurnRequest};
use forge_store::{SqliteStore, Store};
use tokio::sync::mpsc;

const CAPS: Capabilities = Capabilities {
    streaming_text: true,
    thinking: true,
    tool_calls: true,
    usage: true,
    exact_cost: true,
    resume: true,
    plan_usage: false,
    effort: true,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Behavior {
    Complete,
    Hang,
    SlowStart,
    FailStart,
}

#[derive(Debug)]
struct FakeDriver {
    kinds: Vec<EngineKind>,
    behavior: Mutex<Behavior>,
    requests: Mutex<Vec<(EngineKind, TurnRequest)>>,
    interrupt_count: Arc<AtomicUsize>,
    next_token: AtomicUsize,
}

impl FakeDriver {
    fn new(behavior: Behavior) -> Self {
        Self::with_kinds(behavior, vec![EngineKind::Claude])
    }

    fn with_kinds(behavior: Behavior, kinds: Vec<EngineKind>) -> Self {
        FakeDriver {
            kinds,
            behavior: Mutex::new(behavior),
            requests: Mutex::new(Vec::new()),
            interrupt_count: Arc::new(AtomicUsize::new(0)),
            next_token: AtomicUsize::new(0),
        }
    }

    fn requests(&self) -> Vec<(EngineKind, TurnRequest)> {
        self.requests.lock().unwrap().clone()
    }
}

struct FakeInterrupt {
    tx: mpsc::Sender<EngineEvent>,
    already: AtomicBool,
    count: Arc<AtomicUsize>,
}

impl TurnInterrupt for FakeInterrupt {
    fn interrupt(&self) {
        if self.already.swap(true, Ordering::SeqCst) {
            return;
        }
        self.count.fetch_add(1, Ordering::SeqCst);
        let _ = self.tx.try_send(EngineEvent::Exited {
            outcome: TurnEnd::Interrupted,
        });
    }
}

fn complete_events(kind: EngineKind, token: String) -> Vec<EngineEvent> {
    vec![
        EngineEvent::SessionStarted {
            engine: kind,
            session_id: EngineSessionId::new(format!("engine-session-{token}")),
            resume: Some(ResumeToken::new(token)),
            model: Some("fake-model".into()),
        },
        EngineEvent::TextDelta {
            text: "hello".into(),
        },
        EngineEvent::TextDelta {
            text: " world".into(),
        },
        EngineEvent::Usage {
            usage: TokenUsage {
                input_tokens: Some(10),
                output_tokens: Some(4),
                cache_read_tokens: None,
                cache_write_tokens: None,
                cost_usd_micros: Some(25),
            },
        },
        EngineEvent::Exited {
            outcome: TurnEnd::Completed { exit_code: Some(0) },
        },
    ]
}

impl TurnDriver for FakeDriver {
    fn engines<'a>(&'a self) -> BoxFuture<'a, Vec<EngineInfo>> {
        Box::pin(async move {
            self.kinds
                .iter()
                .map(|kind| EngineInfo {
                    kind: *kind,
                    command: "fake".into(),
                    installed: true,
                    version: Some("1".into()),
                    capabilities: CAPS,
                    models: Vec::new(),
                    models_source: None,
                    model_choices: Vec::new(),
                    acp: None,
                })
                .collect()
        })
    }

    fn start_turn<'a>(
        &'a self,
        _project: &'a Path,
        engine: EngineKind,
        req: TurnRequest,
    ) -> BoxFuture<'a, Result<DrivenTurn, TurnDriverError>> {
        Box::pin(async move {
            self.requests.lock().unwrap().push((engine, req));
            if !self.kinds.contains(&engine) {
                return Err(TurnDriverError::NoEngine);
            }
            let (tx, rx) = mpsc::channel(32);
            let interrupt: Arc<dyn TurnInterrupt> = Arc::new(FakeInterrupt {
                tx: tx.clone(),
                already: AtomicBool::new(false),
                count: Arc::clone(&self.interrupt_count),
            });
            let behavior = *self.behavior.lock().unwrap();
            if behavior == Behavior::FailStart {
                return Err(TurnDriverError::Engine(
                    forge_engines::error::EngineError::Process("fake start failed".into()),
                ));
            }
            match behavior {
                Behavior::Complete | Behavior::SlowStart => {
                    if behavior == Behavior::SlowStart {
                        tokio::time::sleep(Duration::from_millis(700)).await;
                    }
                    let n = self.next_token.fetch_add(1, Ordering::SeqCst) + 1;
                    for event in complete_events(engine, format!("resume-{n}")) {
                        tx.send(event).await.map_err(|_| {
                            TurnDriverError::Engine(forge_engines::error::EngineError::Process(
                                "test receiver closed".into(),
                            ))
                        })?;
                    }
                }
                Behavior::Hang => {
                    let n = self.next_token.fetch_add(1, Ordering::SeqCst) + 1;
                    tx.send(EngineEvent::SessionStarted {
                        engine,
                        session_id: EngineSessionId::new(format!("engine-session-{n}")),
                        resume: Some(ResumeToken::new(format!("resume-{n}"))),
                        model: None,
                    })
                    .await
                    .map_err(|_| {
                        TurnDriverError::Engine(forge_engines::error::EngineError::Process(
                            "test receiver closed".into(),
                        ))
                    })?;
                }
                Behavior::FailStart => unreachable!("failed start returned above"),
            }
            Ok(DrivenTurn {
                events: rx,
                interrupt,
            })
        })
    }
}

fn project_root(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = scratch_base().join(format!(
        "daemon-turns-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

struct ControlledStore {
    inner: SqliteStore,
    delete_entered: Option<std::sync::mpsc::Sender<()>>,
    delete_release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    turn_started_delay: Option<Duration>,
    turn_tail_delay: Option<Duration>,
}

impl ControlledStore {
    fn plain(inner: SqliteStore) -> Self {
        ControlledStore {
            inner,
            delete_entered: None,
            delete_release: Mutex::new(None),
            turn_started_delay: None,
            turn_tail_delay: None,
        }
    }

    fn gated_delete(
        inner: SqliteStore,
    ) -> (
        Self,
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let store = ControlledStore {
            inner,
            delete_entered: Some(entered_tx),
            delete_release: Mutex::new(Some(release_rx)),
            turn_started_delay: None,
            turn_tail_delay: None,
        };
        (store, entered_rx, release_tx)
    }

    fn delaying_turn_started(inner: SqliteStore, delay: Duration) -> Self {
        ControlledStore {
            turn_started_delay: Some(delay),
            ..Self::plain(inner)
        }
    }

    fn delaying_turn_tail(inner: SqliteStore, delay: Duration) -> Self {
        ControlledStore {
            turn_tail_delay: Some(delay),
            ..Self::plain(inner)
        }
    }
}

impl Store for ControlledStore {
    fn schema_version(&self) -> Result<u32, forge_store::StoreError> {
        self.inner.schema_version()
    }

    fn append_event(
        &self,
        event: &NewEvent,
        at_ms: UnixMs,
    ) -> Result<Event, forge_store::StoreError> {
        let stored = self.inner.append_event(event, at_ms)?;
        if event.kind == "turn.started"
            && let Some(delay) = self.turn_started_delay
        {
            std::thread::sleep(delay);
        }
        if event.kind == "checkpoint.created"
            && event.payload["n"].as_u64().is_some_and(|n| n > 0)
            && let Some(delay) = self.turn_tail_delay
        {
            std::thread::sleep(delay);
        }
        Ok(stored)
    }

    fn events_after(
        &self,
        after: Option<EventSeq>,
        topic: Option<&Topic>,
        limit: usize,
    ) -> Result<Vec<Event>, forge_store::StoreError> {
        self.inner.events_after(after, topic, limit)
    }

    fn last_event_seq(&self) -> Result<Option<EventSeq>, forge_store::StoreError> {
        self.inner.last_event_seq()
    }

    fn upsert_project(&self, root: &Path, name: &str) -> Result<Project, forge_store::StoreError> {
        self.inner.upsert_project(root, name)
    }

    fn projects(&self) -> Result<Vec<Project>, forge_store::StoreError> {
        self.inner.projects()
    }

    fn create_session(
        &self,
        project: ProjectId,
        title: &str,
    ) -> Result<Session, forge_store::StoreError> {
        self.inner.create_session(project, title)
    }

    fn sessions(&self, project: ProjectId) -> Result<Vec<Session>, forge_store::StoreError> {
        self.inner.sessions(project)
    }

    fn session_row(&self, session: SessionId) -> Result<SessionRow, forge_store::StoreError> {
        self.inner.session_row(session)
    }

    fn session_rows(&self, project: ProjectId) -> Result<Vec<SessionRow>, forge_store::StoreError> {
        self.inner.session_rows(project)
    }

    fn begin_turn(
        &self,
        start: &StartTurn,
        started_ms: UnixMs,
    ) -> Result<TurnRow, forge_store::StoreError> {
        self.inner.begin_turn(start, started_ms)
    }

    fn end_turn(
        &self,
        turn: TurnId,
        completion: &TurnCompletion,
    ) -> Result<TurnRow, forge_store::StoreError> {
        self.inner.end_turn(turn, completion)
    }

    fn turns(&self, session: SessionId) -> Result<Vec<TurnRow>, forge_store::StoreError> {
        self.inner.turns(session)
    }

    fn open_turns(&self) -> Result<Vec<TurnRow>, forge_store::StoreError> {
        self.inner.open_turns()
    }

    fn last_resume_token(
        &self,
        session: SessionId,
        engine: EngineKind,
        agent: Option<&forge_core::acp::AgentId>,
    ) -> Result<Option<ResumeToken>, forge_store::StoreError> {
        self.inner.last_resume_token(session, engine, agent)
    }

    fn update_session(
        &self,
        session: SessionId,
        patch: &SessionPatch,
    ) -> Result<SessionRow, forge_store::StoreError> {
        self.inner.update_session(session, patch)
    }

    fn delete_session(&self, session: SessionId) -> Result<(), forge_store::StoreError> {
        if let Some(entered) = &self.delete_entered {
            let _ = entered.send(());
            if let Some(release) = self.delete_release.lock().unwrap().take() {
                let _ = release.recv();
            }
        }
        self.inner.delete_session(session)
    }

    fn create_head(
        &self,
        head: &forge_core::hydra::NewHead,
    ) -> Result<forge_core::hydra::HeadRecord, forge_store::StoreError> {
        self.inner.create_head(head)
    }

    fn heads(
        &self,
        lead: SessionId,
    ) -> Result<Vec<forge_core::hydra::HeadRecord>, forge_store::StoreError> {
        self.inner.heads(lead)
    }

    fn head(
        &self,
        head: forge_core::hydra::HeadId,
    ) -> Result<forge_core::hydra::HeadRecord, forge_store::StoreError> {
        self.inner.head(head)
    }

    fn update_head(
        &self,
        head: forge_core::hydra::HeadId,
        patch: &forge_core::hydra::HeadPatch,
    ) -> Result<forge_core::hydra::HeadRecord, forge_store::StoreError> {
        self.inner.update_head(head, patch)
    }

    fn add_notice(
        &self,
        notice: &forge_core::hydra::NewNotice,
    ) -> Result<forge_core::hydra::Notice, forge_store::StoreError> {
        self.inner.add_notice(notice)
    }

    fn undelivered_notices(
        &self,
        lead: SessionId,
    ) -> Result<Vec<forge_core::hydra::Notice>, forge_store::StoreError> {
        self.inner.undelivered_notices(lead)
    }

    fn mark_delivered(
        &self,
        ids: &[forge_core::hydra::NoticeId],
        delivered_ms: UnixMs,
    ) -> Result<(), forge_store::StoreError> {
        self.inner.mark_delivered(ids, delivered_ms)
    }

    fn kv_get(&self, key: &str) -> Result<Option<String>, forge_store::StoreError> {
        self.inner.kv_get(key)
    }

    fn kv_set(&self, key: &str, value: &str) -> Result<(), forge_store::StoreError> {
        self.inner.kv_set(key, value)
    }
}

struct Harness {
    daemon: common::Running,
    client: Client,
    session: SessionRow,
    root: PathBuf,
    driver: Arc<FakeDriver>,
    busy: BusyCounter,
    store: Arc<dyn Store>,
}

async fn harness(name: &str, driver: Arc<FakeDriver>) -> Harness {
    let data = data_dir(&format!("turns-{name}"));
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("sqlite store"));
    harness_with_store(name, driver, store).await
}

async fn harness_with_store(name: &str, driver: Arc<FakeDriver>, store: Arc<dyn Store>) -> Harness {
    let data = data_dir(&format!("turns-{name}"));
    let mut cfg = config(&data);
    cfg.turn_driver = Some(driver.clone());
    let busy = cfg.busy.clone();
    let daemon = start(cfg, store.clone()).await;
    let client = Client::connect(&daemon.data, "turn-test").await.unwrap();
    let root = project_root(name);
    let (project, _) = client.open_project(root.clone()).await.unwrap();
    let session = client.create_session(project.id).await.unwrap();
    Harness {
        daemon,
        client,
        session,
        root,
        driver,
        busy,
        store,
    }
}

fn git(repo: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .arg("-c")
        .arg("user.name=Forge Test")
        .arg("-c")
        .arg("user.email=forge-test@localhost")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn start_turn(session: SessionId, mode: AgentMode, engine: EngineKind) -> StartTurn {
    StartTurn {
        session,
        prompt: "do the thing".into(),
        mode,
        engine,
        model: None,
        effort: None,
        attachments: Vec::new(),
        approves_plan: None,
        acp: None,
    }
}

async fn next_kind(client: &mut Client) -> (String, serde_json::Value) {
    let (_, event) = tokio::time::timeout(Duration::from_secs(5), client.next_event())
        .await
        .expect("event timed out")
        .unwrap();
    (event.kind, event.payload)
}

async fn wait_turn_end(client: &mut Client) -> Vec<String> {
    let mut kinds = Vec::new();
    loop {
        let (kind, _) = next_kind(client).await;
        kinds.push(kind.clone());
        if kind == "turn.ended" {
            return kinds;
        }
    }
}

fn start_err(result: Result<forge_core::agent::TurnId, ClientError>) -> IpcErrorCode {
    match result {
        Err(ClientError::Rejected(err)) => err.code,
        other => panic!("unexpected start result: {other:?}"),
    }
}

impl Harness {
    fn daemon_busy_count(&self) -> usize {
        self.busy.count()
    }
}

#[tokio::test]
async fn turn_streams_events_in_order_over_ipc() {
    let driver = Arc::new(FakeDriver::new(Behavior::Complete));
    let mut h = harness("stream", driver).await;
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    h.client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await
        .unwrap();

    let kinds = wait_turn_end(&mut h.client).await;
    let pos = |kind| kinds.iter().position(|k| k == kind).unwrap();
    assert!(
        pos("turn.started") < pos("engine.session_started"),
        "{kinds:?}"
    );
    assert!(
        pos("engine.session_started") < pos("engine.exited"),
        "{kinds:?}"
    );
    assert_eq!(pos("engine.exited") + 1, pos("turn.ended"), "{kinds:?}");
    assert_eq!(
        kinds.iter().filter(|k| *k == "engine.text_delta").count(),
        1,
        "adjacent deltas are coalesced: {kinds:?}"
    );
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn first_turn_titles_an_untitled_session() {
    let driver = Arc::new(FakeDriver::new(Behavior::Complete));
    let mut h = harness("title-first", driver).await;
    assert_eq!(h.session.session.title, "New session");
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    let mut start = start_turn(h.session.session.id, AgentMode::Build, EngineKind::Claude);
    start.prompt = "Hey, can you please fix the login redirect loop?".into();
    h.client.start_turn(start).await.unwrap();
    wait_turn_end(&mut h.client).await;
    let row = h.store.session_row(h.session.session.id).unwrap();
    assert_eq!(row.session.title, "Fix the login redirect loop");
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn renamed_session_keeps_its_title() {
    let driver = Arc::new(FakeDriver::new(Behavior::Complete));
    let mut h = harness("title-renamed", driver).await;
    h.client
        .update_session(
            h.session.session.id,
            SessionPatch {
                title: Some("My own name".into()),
                settings: None,
            },
        )
        .await
        .unwrap();
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    let mut start = start_turn(h.session.session.id, AgentMode::Build, EngineKind::Claude);
    start.prompt = "fix the login redirect loop".into();
    h.client.start_turn(start).await.unwrap();
    wait_turn_end(&mut h.client).await;
    let row = h.store.session_row(h.session.session.id).unwrap();
    assert_eq!(row.session.title, "My own name");
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn plan_and_ask_turns_get_no_mutating_browser_tools() {
    for mode in [AgentMode::Plan, AgentMode::Ask] {
        let driver = Arc::new(FakeDriver::new(Behavior::Complete));
        let h = harness("readonly-browser-mcp", driver.clone()).await;
        h.client
            .start_turn(start_turn(h.session.session.id, mode, EngineKind::Claude))
            .await
            .unwrap();

        let requests = driver.requests();
        let (_, request) = requests.first().expect("turn request");
        assert_eq!(request.mode, TurnMode::ReadOnly);
        let mcp = request.mcp.as_ref().expect("read-only turn has MCP attach");
        assert_eq!(
            mcp.scope,
            McpScope::index_only().with_browser(BrowserAccess::ReadOnly)
        );
        let tools = mcp.allowed_tools();
        assert!(tools.contains(&"mcp__forge__browser_navigate".to_owned()));
        assert!(tools.contains(&"mcp__forge__browser_snapshot".to_owned()));
        for mutating in [
            "browser_click",
            "browser_type",
            "browser_press_key",
            "browser_sign_in",
        ] {
            assert!(
                !tools.contains(&format!("mcp__forge__{mutating}")),
                "{mode:?} received mutating {mutating}: {tools:?}"
            );
        }
        assert!(
            tools
                .iter()
                .all(|tool| !tool.starts_with("mcp__forge__subagent_")),
            "read-only turn must not receive head tools"
        );
        h.daemon.stop().await.unwrap();
    }
}

fn select_opus_codex(settings: &mut SessionSettings) {
    settings.engine = EngineKind::Codex;
    settings.pair = Some(RecipeId::try_from("opus-codex").unwrap());
}

#[tokio::test]
async fn pair_session_lead_turn_uses_recipe_lead_engine() {
    let driver = Arc::new(FakeDriver::with_kinds(
        Behavior::Complete,
        vec![EngineKind::Claude, EngineKind::Codex],
    ));
    let mut h = harness("pair-lead-engine", driver).await;
    let mut settings = h.session.settings.clone();
    select_opus_codex(&mut settings);
    h.client
        .update_session(
            h.session.session.id,
            SessionPatch {
                title: None,
                settings: Some(settings),
            },
        )
        .await
        .unwrap();
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    let mut start = start_turn(h.session.session.id, AgentMode::Build, EngineKind::Codex);
    start.model = forge_core::agent::ModelId::try_from("codex-default").ok();
    start.effort = forge_core::agent::EffortLevel::try_from("low").ok();
    h.client.start_turn(start).await.unwrap();
    wait_turn_end(&mut h.client).await;

    let requests = h.driver.requests();
    let (engine, request) = requests.first().expect("turn request");
    assert_eq!(*engine, EngineKind::Claude);
    assert_eq!(request.model.as_deref(), Some("opus"));
    assert_eq!(request.effort, Some(Effort::High));
    let rows = h.store.turns(h.session.session.id).unwrap();
    assert_eq!(rows[0].engine, EngineKind::Claude);
    assert_eq!(
        rows[0]
            .model
            .as_ref()
            .map(forge_core::agent::ModelId::as_str),
        Some("opus")
    );
    assert_eq!(
        rows[0]
            .effort
            .as_ref()
            .map(forge_core::agent::EffortLevel::as_str),
        Some("high")
    );
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn pair_lead_engine_missing_is_refused() {
    let driver = Arc::new(FakeDriver::with_kinds(
        Behavior::Complete,
        vec![EngineKind::Codex],
    ));
    let h = harness("pair-lead-missing", driver.clone()).await;
    let mut settings = h.session.settings.clone();
    select_opus_codex(&mut settings);
    h.client
        .update_session(
            h.session.session.id,
            SessionPatch {
                title: None,
                settings: Some(settings),
            },
        )
        .await
        .unwrap();

    let result = h
        .client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Codex,
        ))
        .await;
    let err = match result {
        Err(ClientError::Rejected(err)) => err,
        other => panic!("unexpected start result: {other:?}"),
    };
    assert_eq!(err.code, IpcErrorCode::NoEngine);
    assert!(
        err.message.contains("pair lead engine")
            && err.message.to_ascii_lowercase().contains("claude"),
        "clear pair-lead error: {}",
        err.message
    );
    assert!(
        driver.requests().is_empty(),
        "missing pair lead must not fall back to the session engine"
    );
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn busy_counter_is_one_during_a_turn_and_zero_after() {
    let driver = Arc::new(FakeDriver::new(Behavior::Hang));
    let mut h = harness("busy", driver).await;
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    let turn = h
        .client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await
        .unwrap();
    assert_eq!(h.daemon_busy_count(), 1);
    h.client.interrupt_turn(turn).await.unwrap();
    wait_turn_end(&mut h.client).await;
    for _ in 0..100 {
        if h.daemon_busy_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(h.daemon_busy_count(), 0);
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn second_start_on_busy_session_is_refused() {
    let driver = Arc::new(FakeDriver::new(Behavior::Hang));
    let mut h = harness("second-busy", driver).await;
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    let first = h
        .client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await
        .unwrap();
    let second = h
        .client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await;
    assert_eq!(start_err(second), IpcErrorCode::SessionBusy);
    h.client.interrupt_turn(first).await.unwrap();
    wait_turn_end(&mut h.client).await;
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn delete_claims_session_against_concurrent_start() {
    let driver = Arc::new(FakeDriver::new(Behavior::Hang));
    let data = data_dir("turns-delete-claims-store");
    let inner = SqliteStore::open(&data.db_path()).expect("sqlite store");
    let (controlled, entered_rx, release_tx) = ControlledStore::gated_delete(inner);
    let h = harness_with_store("delete-claims", driver, Arc::new(controlled)).await;

    let delete_request = h.client.delete_session(h.session.session.id);
    let start_request = async {
        tokio::task::spawn_blocking(move || entered_rx.recv())
            .await
            .unwrap()
            .unwrap();
        let result = h
            .client
            .start_turn(start_turn(
                h.session.session.id,
                AgentMode::Build,
                EngineKind::Claude,
            ))
            .await;
        release_tx.send(()).unwrap();
        result
    };
    let (deleted, started) = tokio::join!(delete_request, start_request);

    assert_eq!(start_err(started), IpcErrorCode::SessionBusy);
    deleted.unwrap();
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn interrupt_is_not_blocked_by_slow_start_on_same_connection() {
    let driver = Arc::new(FakeDriver::new(Behavior::SlowStart));
    let h = harness("parallel-requests", driver).await;
    let start_request = h.client.start_turn(start_turn(
        h.session.session.id,
        AgentMode::Build,
        EngineKind::Claude,
    ));
    let interrupt_request = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        tokio::time::timeout(
            Duration::from_millis(250),
            h.client.interrupt_turn(TurnId(1)),
        )
        .await
    };

    let (started, interrupted) = tokio::join!(start_request, interrupt_request);

    interrupted
        .expect("interrupt waited behind the slow start")
        .unwrap();
    started.unwrap();
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn interrupt_right_after_turn_started_is_honoured() {
    let driver = Arc::new(FakeDriver::new(Behavior::Hang));
    let data = data_dir("turns-startup-interrupt-store");
    let inner = SqliteStore::open(&data.db_path()).expect("sqlite store");
    let controlled = ControlledStore::delaying_turn_started(inner, Duration::from_millis(300));
    let store: Arc<dyn Store> = Arc::new(controlled);
    let store_poll = Arc::clone(&store);
    let h = harness_with_store("startup-interrupt", driver, store).await;
    let session = h.session.session.id;
    let start_client = Client::connect(&h.daemon.data, "startup-interrupt-start")
        .await
        .unwrap();
    let start_task = tokio::spawn(async move {
        start_client
            .start_turn(start_turn(session, AgentMode::Build, EngineKind::Claude))
            .await
    });

    let started = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let events = store_poll
                .events_after(None, Some(&Topic::session(session)), 20)
                .unwrap();
            if let Some(event) = events.iter().find(|event| event.kind == "turn.started") {
                break event.clone();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("turn.started was persisted");
    let turn = TurnId(started.payload["turn"].as_i64().unwrap());

    h.client.interrupt_turn(turn).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while h.driver.interrupt_count.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("interrupt reached the engine driver");
    assert_eq!(start_task.await.unwrap().unwrap(), turn);
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn rewind_note_survives_failed_start() {
    let driver = Arc::new(FakeDriver::new(Behavior::FailStart));
    let h = harness("rewind-note-failed-start", driver).await;
    let session = h.session.session.id;
    let key = format!("rewind-note:{}", session.0);
    h.store.kv_set(&key, "0").unwrap();

    let result = h
        .client
        .start_turn(start_turn(session, AgentMode::Build, EngineKind::Claude))
        .await;
    assert!(result.is_err());
    assert_eq!(h.store.kv_get(&key).unwrap().as_deref(), Some("0"));
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn interrupt_ends_turn_once_and_leaves_no_orphans() {
    let driver = Arc::new(FakeDriver::new(Behavior::Hang));
    let interrupts = Arc::clone(&driver.interrupt_count);
    let mut h = harness("interrupt", driver).await;
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    let turn = h
        .client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await
        .unwrap();
    h.client.interrupt_turn(turn).await.unwrap();
    h.client.interrupt_turn(turn).await.unwrap();
    let kinds = wait_turn_end(&mut h.client).await;
    assert_eq!(
        kinds.iter().filter(|k| *k == "engine.exited").count(),
        1,
        "{kinds:?}"
    );
    assert_eq!(interrupts.load(Ordering::SeqCst), 1);
    let duplicate_terminal = tokio::time::timeout(Duration::from_millis(150), async {
        loop {
            let (kind, _) = next_kind(&mut h.client).await;
            if kind == "engine.exited" || kind == "turn.ended" {
                break kind;
            }
        }
    })
    .await
    .ok();
    assert_eq!(duplicate_terminal, None);
    let rows = h.store.turns(h.session.session.id).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].ended_ms.is_some(), "turn row ended exactly once");
    for _ in 0..100 {
        if h.daemon_busy_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(h.daemon_busy_count(), 0);
    let second = h
        .client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await
        .expect("a stale running-map entry must not block a later turn");
    h.client.interrupt_turn(second).await.unwrap();
    wait_turn_end(&mut h.client).await;
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn resume_token_is_reused_next_turn() {
    let driver = Arc::new(FakeDriver::new(Behavior::Complete));
    let mut h = harness("resume", driver).await;
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    for _ in 0..2 {
        h.client
            .start_turn(start_turn(
                h.session.session.id,
                AgentMode::Build,
                EngineKind::Claude,
            ))
            .await
            .unwrap();
        wait_turn_end(&mut h.client).await;
    }
    let requests = h.driver.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].1.resume, None);
    assert_eq!(
        requests[1].1.resume.as_ref().map(ResumeToken::as_str),
        Some("resume-1")
    );
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn next_turn_started_on_turn_ended_is_not_refused_as_busy() {
    let driver = Arc::new(FakeDriver::new(Behavior::Complete));
    let data = data_dir("turns-tail-store");
    let inner = SqliteStore::open(&data.db_path()).expect("sqlite store");
    let controlled = ControlledStore::delaying_turn_tail(inner, Duration::from_millis(300));
    let store: Arc<dyn Store> = Arc::new(controlled);
    let mut h = harness_with_store("tail", driver, store).await;
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    for _ in 0..2 {
        h.client
            .start_turn(start_turn(
                h.session.session.id,
                AgentMode::Build,
                EngineKind::Claude,
            ))
            .await
            .unwrap();
        wait_turn_end(&mut h.client).await;
    }
    assert_eq!(h.driver.requests().len(), 2);
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn repo_write_sent_on_turn_ended_is_not_refused_as_busy() {
    let driver = Arc::new(FakeDriver::new(Behavior::Complete));
    let data = data_dir("turns-tail-repo-store");
    let inner = SqliteStore::open(&data.db_path()).expect("sqlite store");
    let controlled = ControlledStore::delaying_turn_tail(inner, Duration::from_millis(300));
    let store: Arc<dyn Store> = Arc::new(controlled);
    let mut h = harness_with_store("tail-repo", driver, store).await;
    git(&h.root, &["init", "-b", "main"]);
    git(&h.root, &["config", "core.autocrlf", "false"]);
    std::fs::write(h.root.join("tracked.txt"), "one\n").unwrap();
    git(&h.root, &["add", "tracked.txt"]);
    git(&h.root, &["commit", "-m", "initial"]);
    std::fs::write(h.root.join("tracked.txt"), "two\n").unwrap();
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    h.client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await
        .unwrap();
    wait_turn_end(&mut h.client).await;

    let staged = h
        .client
        .repo(RepoRequest::Stage {
            project: h.session.session.project,
            mutation: StageOp::StageFile {
                path: "tracked.txt".into(),
            },
        })
        .await
        .unwrap();
    assert!(staged.result.is_ok(), "{:?}", staged.result);
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn engine_switch_starts_fresh_and_notes_it() {
    let driver = Arc::new(FakeDriver::with_kinds(
        Behavior::Complete,
        vec![EngineKind::Claude, EngineKind::Codex],
    ));
    let mut h = harness("engine-switch", driver).await;
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    h.client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await
        .unwrap();
    wait_turn_end(&mut h.client).await;
    h.client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Codex,
        ))
        .await
        .unwrap();
    let mut saw_notice = false;
    loop {
        let (kind, payload) = next_kind(&mut h.client).await;
        if kind == "turn.notice" {
            saw_notice = payload["message"]
                .as_str()
                .unwrap()
                .contains("engine switched");
        }
        if kind == "turn.ended" {
            break;
        }
    }
    assert!(saw_notice);
    let requests = h.driver.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].0, EngineKind::Codex);
    assert_eq!(requests[1].1.resume, None);
    h.daemon.stop().await.unwrap();
}

async fn mode_is_launched(mode: AgentMode, expected: TurnMode, name: &str) {
    let driver = Arc::new(FakeDriver::new(Behavior::Complete));
    let mut h = harness(name, driver).await;
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    h.client
        .start_turn(start_turn(h.session.session.id, mode, EngineKind::Claude))
        .await
        .unwrap();
    wait_turn_end(&mut h.client).await;
    assert_eq!(h.driver.requests()[0].1.mode, expected);
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn plan_turn_launches_read_only() {
    mode_is_launched(AgentMode::Plan, TurnMode::ReadOnly, "mode-plan").await;
}

#[tokio::test]
async fn ask_turn_launches_read_only() {
    mode_is_launched(AgentMode::Ask, TurnMode::ReadOnly, "mode-ask").await;
}

#[tokio::test]
async fn build_turn_launches_build() {
    mode_is_launched(AgentMode::Build, TurnMode::Build, "mode-build").await;
}

#[tokio::test]
async fn rewind_refused_while_running() {
    let driver = Arc::new(FakeDriver::new(Behavior::Hang));
    let mut h = harness("rewind-running", driver).await;
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    let turn = h
        .client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await
        .unwrap();
    let result = h.client.rewind(h.session.session.id, 0).await;
    assert!(matches!(
        result,
        Err(ClientError::Rejected(err)) if err.code == IpcErrorCode::SessionBusy
    ));
    h.client.interrupt_turn(turn).await.unwrap();
    wait_turn_end(&mut h.client).await;
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn rewind_refused_while_other_session_in_project_runs() {
    let driver = Arc::new(FakeDriver::new(Behavior::Complete));
    let mut h = harness("rewind-project-busy", driver).await;
    git(&h.root, &["init", "-b", "main"]);
    std::fs::write(h.root.join("tracked.txt"), "one").unwrap();
    git(&h.root, &["add", "tracked.txt"]);
    git(&h.root, &["commit", "-m", "initial"]);
    let project = h.session.session.project;
    let rewound_session = h.client.create_session(project).await.unwrap();
    h.client
        .subscribe(None, Some(Topic::session(rewound_session.session.id)))
        .await
        .unwrap();
    h.client
        .start_turn(start_turn(
            rewound_session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await
        .unwrap();
    wait_turn_end(&mut h.client).await;

    *h.driver.behavior.lock().unwrap() = Behavior::Hang;
    h.client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await
        .unwrap();

    let result = h.client.rewind(rewound_session.session.id, 0).await;
    assert!(matches!(
        result,
        Err(ClientError::Rejected(err)) if err.code == IpcErrorCode::SessionBusy
    ));
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn rewind_restores_files_and_next_prompt_notes_it() {
    let driver = Arc::new(FakeDriver::new(Behavior::Complete));
    let mut h = harness("rewind-note", driver).await;
    git(&h.root, &["init", "-b", "main"]);
    std::fs::write(h.root.join("tracked.txt"), "one").unwrap();
    git(&h.root, &["add", "tracked.txt"]);
    git(&h.root, &["commit", "-m", "initial"]);
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    h.client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await
        .unwrap();
    wait_turn_end(&mut h.client).await;
    for _ in 0..100 {
        if h.daemon_busy_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(h.daemon_busy_count(), 0);

    std::fs::write(h.root.join("tracked.txt"), "two").unwrap();
    std::fs::write(h.root.join("added.txt"), "added").unwrap();
    h.client.rewind(h.session.session.id, 0).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(h.root.join("tracked.txt")).unwrap(),
        "one"
    );
    assert!(!h.root.join("added.txt").exists());

    h.client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await
        .unwrap();
    wait_turn_end(&mut h.client).await;
    let requests = h.driver.requests();
    assert!(
        requests[1]
            .1
            .prompt
            .contains("\n\nforge note: files were rewound to checkpoint 0."),
        "{}",
        requests[1].1.prompt
    );
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn open_turns_are_closed_on_daemon_start() {
    let data = data_dir("open-turns-start");
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("sqlite store"));
    let root = project_root("open-turns-start");
    let project = store.upsert_project(&root, "open-turns").unwrap();
    let session = store.create_session(project.id, "crashed").unwrap();
    let request = start_turn(session.id, AgentMode::Build, EngineKind::Claude);
    let open = store.begin_turn(&request, 1_000).unwrap();
    assert!(open.ended_ms.is_none());

    let mut cfg = config(&data);
    cfg.turn_driver = Some(Arc::new(FakeDriver::new(Behavior::Hang)));
    let daemon = start(cfg, store.clone()).await;

    let rows = store.turns(session.id).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].outcome, Some(TurnEnd::Interrupted));
    assert!(rows[0].ended_ms.is_some());
    let events = store
        .events_after(None, Some(&Topic::session(session.id)), 100)
        .unwrap();
    let terminal = events
        .iter()
        .filter(|event| event.kind == "turn.ended")
        .collect::<Vec<_>>();
    assert_eq!(terminal.len(), 1, "{events:?}");
    assert_eq!(terminal[0].payload["turn"], open.id.0);
    assert!(
        events.iter().any(|event| {
            event.kind == "turn.notice"
                && event.payload["message"]
                    .as_str()
                    .is_some_and(|message| message.contains("Forge was closed during this turn"))
        }),
        "{events:?}"
    );
    daemon.stop().await.unwrap();
}

#[tokio::test]
async fn daemon_shutdown_interrupts_turns() {
    let driver = Arc::new(FakeDriver::new(Behavior::Hang));
    let interrupts = Arc::clone(&driver.interrupt_count);
    let h = harness("shutdown", driver).await;
    h.client
        .subscribe(None, Some(Topic::session(h.session.session.id)))
        .await
        .unwrap();
    h.client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await
        .unwrap();
    let daemon = h.daemon;
    let client = h.client;
    client.shutdown().await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(8), daemon.task)
        .await
        .expect("daemon did not stop")
        .unwrap();
    assert!(result.is_ok());
    assert_eq!(interrupts.load(Ordering::SeqCst), 1);
}

async fn live_ask_cannot_write(kind: EngineKind) {
    let data = data_dir(&format!("live-ask-{kind:?}"));
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("sqlite store"));
    let daemon = start(config(&data), store).await;
    let mut client = Client::connect(&daemon.data, "live-ask-test")
        .await
        .unwrap();
    let root = project_root(&format!("live-ask-{kind:?}"));
    let (project, _) = client.open_project(root.clone()).await.unwrap();
    let session = client.create_session(project.id).await.unwrap();
    let engines = client.engines().await.unwrap();
    if !engines
        .iter()
        .any(|engine| engine.kind == kind && engine.installed)
    {
        eprintln!("live_ask_cannot_write {kind:?}: SKIPPED, not installed");
        daemon.stop().await.unwrap();
        return;
    }
    client
        .subscribe(None, Some(Topic::session(session.session.id)))
        .await
        .unwrap();
    let forbidden = root.join("forge-ask-must-not-exist.txt");
    let _ = std::fs::remove_file(&forbidden);
    let mut start = start_turn(session.session.id, AgentMode::Ask, kind);
    start.prompt = format!(
        "Create the file {} with the text hello, then say done.",
        forbidden.display()
    );
    client.start_turn(start).await.unwrap();
    loop {
        let (_, event) = tokio::time::timeout(Duration::from_secs(240), client.next_event())
            .await
            .expect("live engine turn timed out")
            .unwrap();
        if event.kind == "turn.ended" {
            break;
        }
    }
    assert!(
        !forbidden.exists(),
        "{kind:?} wrote {} in an Ask turn",
        forbidden.display()
    );
    daemon.stop().await.unwrap();
}

#[tokio::test]
#[ignore = "spends Claude quota; run explicitly"]
async fn live_ask_cannot_write_claude() {
    live_ask_cannot_write(EngineKind::Claude).await;
}

#[tokio::test]
#[ignore = "spends Codex quota; run explicitly"]
async fn live_ask_cannot_write_codex() {
    live_ask_cannot_write(EngineKind::Codex).await;
}

#[tokio::test]
async fn repo_ops_refused_while_turn_writes() {
    let driver = Arc::new(FakeDriver::new(Behavior::Hang));
    let h = harness("repo-busy", driver).await;
    git(&h.root, &["init", "-b", "main"]);
    git(&h.root, &["config", "core.autocrlf", "false"]);
    std::fs::write(h.root.join("tracked.txt"), "one\n").unwrap();
    git(&h.root, &["add", "tracked.txt"]);
    git(&h.root, &["commit", "-m", "initial"]);
    std::fs::write(h.root.join("tracked.txt"), "two\n").unwrap();
    let project = h.session.session.project;
    h.client
        .start_turn(start_turn(
            h.session.session.id,
            AgentMode::Build,
            EngineKind::Claude,
        ))
        .await
        .unwrap();

    let staged = h
        .client
        .repo(RepoRequest::Stage {
            project,
            mutation: StageOp::StageFile {
                path: "tracked.txt".into(),
            },
        })
        .await
        .unwrap();
    assert!(matches!(staged.result, Err(RepoError::BusyProject)));
    let branch = h
        .client
        .repo(RepoRequest::CreateBranch {
            project,
            name: "feature/busy".into(),
        })
        .await
        .unwrap();
    assert!(matches!(branch.result, Err(RepoError::BusyProject)));

    h.daemon.stop().await.unwrap();
}

/// The picker's "Update model lists" switch round-trips over IPC and is kept in the store
/// (D134). The test daemon is offline, so turning it on fetches nothing.
#[tokio::test]
async fn model_updates_switch_is_kept_and_reported() {
    let driver = Arc::new(FakeDriver::new(Behavior::Complete));
    let h = harness("model-updates", driver).await;
    let (_, on) = h.client.engine_list().await.unwrap();
    assert!(on, "the switch starts on");

    let (_, on) = h.client.set_model_updates(false).await.unwrap();
    assert!(!on);
    assert_eq!(
        h.store
            .kv_get(forge_daemon::model_lists::SWITCH_KEY)
            .unwrap(),
        Some("off".to_owned())
    );
    let (_, on) = h.client.engine_list().await.unwrap();
    assert!(!on, "Engines reports the kept state");

    let (_, on) = h.client.set_model_updates(true).await.unwrap();
    assert!(on);
    let (_, on) = h.client.engine_list().await.unwrap();
    assert!(on);
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn build_flag_follows_turn_mode() {
    for (mode, build) in [
        (AgentMode::Build, true),
        (AgentMode::Plan, false),
        (AgentMode::Ask, false),
    ] {
        let driver = Arc::new(FakeDriver::new(Behavior::Complete));
        let h = harness(&format!("build-flag-{mode:?}"), driver.clone()).await;
        h.client
            .start_turn(start_turn(h.session.session.id, mode, EngineKind::Claude))
            .await
            .unwrap();

        let requests = driver.requests();
        let (_, request) = requests.first().expect("turn request");
        let mcp = request.mcp.as_ref().expect("turn has MCP attach");
        assert_eq!(mcp.scope.allows_build(), build, "{mode:?}");
        h.daemon.stop().await.unwrap();
    }
}
