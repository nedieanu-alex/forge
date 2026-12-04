#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{config, data_dir, scratch_base, start};
use forge_core::agent::{AgentEvent, AgentMode, StartTurn, TurnId};
use forge_core::engine::{
    Capabilities, EngineEvent, EngineKind, EngineSessionId, ResumeToken, TokenUsage, TurnEnd,
};
use forge_core::hydra::McpCap;
use forge_core::ipc::EngineInfo;
use forge_core::surface::{SurfaceError, SurfaceErrorCode};
use forge_core::{ProjectId, SessionId, Topic};
use forge_daemon::client::{self, Client};
use forge_daemon::turns::{DrivenTurn, TurnDriver, TurnDriverError, TurnInterrupt};
use forge_engines::backend::{BoxFuture, TurnRequest};
use forge_store::SqliteStore;
use serde_json::{Value, json};
use tokio::sync::mpsc;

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

#[derive(Debug, Default)]
struct Recorder {
    requests: Mutex<Vec<TurnRequest>>,
    next: AtomicUsize,
}

struct Stop {
    tx: mpsc::Sender<EngineEvent>,
    done: AtomicBool,
}

impl TurnInterrupt for Stop {
    fn interrupt(&self) {
        if !self.done.swap(true, Ordering::SeqCst) {
            let _ = self.tx.try_send(EngineEvent::Exited {
                outcome: TurnEnd::Interrupted,
            });
        }
    }
}

impl TurnDriver for Recorder {
    fn engines<'a>(&'a self) -> BoxFuture<'a, Vec<EngineInfo>> {
        Box::pin(async move {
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
        engine: EngineKind,
        req: TurnRequest,
    ) -> BoxFuture<'a, Result<DrivenTurn, TurnDriverError>> {
        Box::pin(async move {
            let hold = req.prompt.contains("hold");
            self.requests.lock().unwrap().push(req);
            let n = self.next.fetch_add(1, Ordering::SeqCst);
            let (tx, rx) = mpsc::channel(16);
            let mut events = vec![EngineEvent::SessionStarted {
                engine,
                session_id: EngineSessionId::new(format!("engine-{n}")),
                resume: Some(ResumeToken::new(format!("resume-{n}"))),
                model: None,
            }];
            if !hold {
                events.push(EngineEvent::Usage {
                    usage: TokenUsage {
                        input_tokens: Some(12_345),
                        output_tokens: Some(1_100),
                        ..TokenUsage::default()
                    },
                });
                events.push(EngineEvent::Exited {
                    outcome: TurnEnd::Completed { exit_code: Some(0) },
                });
            }
            for event in events {
                let _ = tx.send(event).await;
            }
            Ok(DrivenTurn {
                events: rx,
                interrupt: Arc::new(Stop {
                    tx,
                    done: AtomicBool::new(false),
                }),
            })
        })
    }
}

struct Harness {
    daemon: common::Running,
    client: Client,
    driver: Arc<Recorder>,
    project: ProjectId,
    session: SessionId,
}

fn project_root(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = scratch_base().join(format!(
        "daemon-surface-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

async fn harness(name: &str) -> Harness {
    let data = data_dir(&format!("surface-{name}"));
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("sqlite store"));
    let driver = Arc::new(Recorder::default());
    let mut cfg = config(&data);
    cfg.turn_driver = Some(driver.clone());
    let daemon = start(cfg, store).await;
    let client = Client::connect(&daemon.data, "surface-test").await.unwrap();
    let (project, _) = client.open_project(project_root(name)).await.unwrap();
    let session = client.create_session(project.id).await.unwrap();
    Harness {
        daemon,
        client,
        driver,
        project: project.id,
        session: session.session.id,
    }
}

fn turn(session: SessionId, mode: AgentMode, prompt: &str) -> StartTurn {
    StartTurn {
        session,
        prompt: prompt.into(),
        mode,
        engine: EngineKind::Claude,
        model: None,
        effort: None,
        attachments: Vec::new(),
        approves_plan: None,
        acp: None,
    }
}

impl Harness {
    async fn agent(&self, session: SessionId, mode: AgentMode) -> (McpCap, TurnId) {
        let turn_id = self
            .client
            .start_turn(turn(session, mode, "hold the turn open"))
            .await
            .unwrap();
        let cap = self
            .driver
            .requests
            .lock()
            .unwrap()
            .last()
            .and_then(|req| req.mcp.as_ref())
            .map(|mcp| mcp.cap.clone())
            .expect("turn has an MCP cap");
        (cap, turn_id)
    }

    async fn act(
        &self,
        cap: Option<&McpCap>,
        action: &str,
        input: Value,
    ) -> Result<Value, SurfaceError> {
        self.client
            .act(cap.cloned(), action, input)
            .await
            .unwrap()
            .map(|out| json!({"text": out.text, "data": out.data}))
    }

    async fn read(
        &self,
        cap: Option<&McpCap>,
        resource: &str,
        params: Value,
    ) -> Result<Value, SurfaceError> {
        self.client
            .read(cap.cloned(), resource, params)
            .await
            .unwrap()
            .map(|out| json!({"text": out.text, "data": out.data}))
    }

    async fn finish(self, turns: &[TurnId]) {
        for turn_id in turns {
            self.client.interrupt_turn(*turn_id).await.unwrap();
        }
        self.daemon.stop().await.unwrap();
    }
}

fn code<T: std::fmt::Debug>(result: Result<T, SurfaceError>) -> SurfaceErrorCode {
    result.expect_err("expected a surface error").code
}

fn row_ids(value: &Value) -> Vec<i64> {
    value["data"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_i64().unwrap())
        .collect()
}

#[tokio::test]
async fn read_sessions_lists_the_same_rows_as_list_sessions() {
    let h = harness("read-sessions").await;
    for _ in 0..2 {
        h.client.create_session(h.project).await.unwrap();
    }
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let mut typed: Vec<i64> = h
        .client
        .list_sessions(h.project)
        .await
        .unwrap()
        .iter()
        .map(|row| row.session.id.0)
        .collect();
    typed.sort_unstable_by(|a, b| b.cmp(a));

    let agent = h.read(Some(&cap), "sessions", json!({})).await.unwrap();
    assert_eq!(row_ids(&agent), typed);
    let first = agent["text"]
        .as_str()
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_owned();
    assert!(
        first.starts_with(&format!(
            "sessions · project {} · 3 total · rev ",
            h.project.0
        )),
        "{first}"
    );
    let user = h
        .read(
            None,
            "sessions",
            json!({"project": h.project.0, "format": "json"}),
        )
        .await
        .unwrap();
    assert_eq!(row_ids(&user), typed);
    let page = h
        .read(
            Some(&cap),
            "sessions",
            json!({"limit": 1, "after": typed[0]}),
        )
        .await
        .unwrap();
    assert_eq!(row_ids(&page), [typed[1]]);
    h.finish(&[held]).await;
}

#[tokio::test]
async fn act_session_create_reaches_the_typed_handler() {
    let h = harness("act-create").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let mut listener = Client::connect(&h.daemon.data, "surface-listener")
        .await
        .unwrap();
    let after = h.client.status().await.unwrap().last_seq;
    listener.subscribe(after, None).await.unwrap();

    let typed = h.client.create_session(h.project).await.unwrap().session.id;
    let acted = h
        .act(Some(&cap), "session.create", json!({}))
        .await
        .unwrap();
    let created = SessionId(acted["data"]["session"].as_i64().unwrap());
    assert_eq!(
        acted["text"].as_str().unwrap(),
        format!(
            "created session #{} in project {} (idle, claude default)",
            created.0, h.project.0
        )
    );
    assert_eq!(acted["data"]["project"], json!(h.project.0));

    let rows = h.client.list_sessions(h.project).await.unwrap();
    assert!(rows.iter().any(|row| row.session.id == created));

    let mut typed_kinds = Vec::new();
    let mut acted_kinds = Vec::new();
    while acted_kinds.is_empty() {
        let (_, event) = tokio::time::timeout(Duration::from_secs(5), listener.next_event())
            .await
            .expect("event timed out")
            .unwrap();
        if event.topic != Topic::project(h.project) {
            continue;
        }
        let Ok(AgentEvent::SessionUpdated(row)) = serde_json::from_value(event.payload) else {
            continue;
        };
        if row.session.id == typed {
            typed_kinds.push(event.kind);
        } else if row.session.id == created {
            acted_kinds.push(event.kind);
        }
    }
    assert_eq!(typed_kinds, ["session.updated"]);
    assert_eq!(acted_kinds, typed_kinds);
    h.finish(&[held]).await;
}

#[tokio::test]
async fn agent_cannot_touch_another_project_without_grant() {
    let h = harness("grant").await;
    let (other, _) = h
        .client
        .open_project(project_root("grant-other"))
        .await
        .unwrap();
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let create = h
        .act(Some(&cap), "session.create", json!({"project": other.id.0}))
        .await;
    assert_eq!(code(create), SurfaceErrorCode::NeedsGrant);
    let read = h
        .read(Some(&cap), "sessions", json!({"project": other.id.0}))
        .await;
    assert_eq!(code(read), SurfaceErrorCode::NeedsGrant);
    assert!(h.client.list_sessions(other.id).await.unwrap().is_empty());
    let wait = h
        .client
        .wait(Some(cap.clone()), Vec::new(), Some(SessionId(i64::MAX)), 1)
        .await
        .unwrap();
    assert_eq!(code(wait), SurfaceErrorCode::NotFound);

    let projects = h.read(Some(&cap), "projects", json!({})).await.unwrap();
    assert_eq!(row_ids(&projects), [h.project.0]);
    assert_eq!(projects["data"]["total"], json!(2));
    assert_eq!(projects["data"]["hidden"], json!(1));
    let everyone = h.read(None, "projects", json!({})).await.unwrap();
    assert_eq!(everyone["data"]["hidden"], json!(0));

    let own = h
        .act(
            Some(&cap),
            "session.create",
            json!({"project": h.project.0}),
        )
        .await;
    assert!(own.is_ok(), "{own:?}");
    h.finish(&[held]).await;
}

#[tokio::test]
async fn plan_turn_cap_cannot_write() {
    let h = harness("plan-cap").await;
    let (cap, held) = h.agent(h.session, AgentMode::Plan).await;

    let refused = h.act(Some(&cap), "session.create", json!({})).await;
    let err = refused.expect_err("plan turns only read");
    assert_eq!(err.code, SurfaceErrorCode::NotAllowed);
    assert!(err.message.contains("switch to Build"), "{}", err.message);
    assert_eq!(h.client.list_sessions(h.project).await.unwrap().len(), 1);
    assert!(h.read(Some(&cap), "sessions", json!({})).await.is_ok());

    let forged = McpCap::try_from("0".repeat(32)).unwrap();
    let unknown = h.read(Some(&forged), "sessions", json!({})).await;
    assert_eq!(code(unknown), SurfaceErrorCode::NotAllowed);
    h.finish(&[held]).await;
}

#[tokio::test]
async fn unknown_action_and_bad_input_errors() {
    let h = harness("errors").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let cap = Some(&cap);
    let texts = [
        h.act(cap, "sesion.create", json!({})).await,
        h.act(cap, "session.create", json!({"titel": "x"})).await,
        h.act(cap, "session.create", json!({"project": "three"}))
            .await,
        h.read(cap, "sesions", json!({})).await,
        h.read(cap, "sessions", json!({"limit": 500})).await,
    ]
    .into_iter()
    .map(|result| result.expect_err("expected an error").to_text())
    .chain([h
        .client
        .wait(cap.cloned(), vec!["turn.ended".into()], None, 1)
        .await
        .unwrap()
        .expect_err("unknown topic")
        .to_text()])
    .collect::<Vec<_>>();
    let expected = [
        "unknown_action: no action `sesion.create`\nvalid: session.create\nnext: call forge_find to list ids",
        "bad_input: `session.create`: unknown field `titel`\nvalid: project\nexample: forge_do(\"session.create\", {})\nnext: did you mean `project`?",
        "bad_input: `session.create`: field `project` must be an integer\nexample: forge_do(\"session.create\", {})\nnext: input: project?: int",
        "unknown_resource: no resource `sesions`\nvalid: sessions, projects\nnext: call forge_find to list ids",
        "bad_input: `sessions`: field `limit` must be within 1..100\nexample: forge_read(\"sessions\", {})\nnext: input: limit?: 1..100, after?: int, project?: int",
        "unknown_topic: no topic `turn.ended`\nvalid: session.turn.ended\nnext: call forge_find to list ids",
    ];
    assert_eq!(texts, expected);
    h.finish(&[held]).await;
}

#[tokio::test]
async fn user_actor_act_needs_project() {
    let h = harness("user-project").await;
    let missing = h.act(None, "session.create", json!({})).await;
    let err = missing.expect_err("user must name a project");
    assert_eq!(err.code, SurfaceErrorCode::BadInput);
    assert!(err.to_text().contains("project"), "{}", err.to_text());
    assert_eq!(h.client.list_sessions(h.project).await.unwrap().len(), 1);

    let made = h
        .act(None, "session.create", json!({"project": h.project.0}))
        .await
        .unwrap();
    assert_eq!(made["data"]["project"], json!(h.project.0));
    assert_eq!(h.client.list_sessions(h.project).await.unwrap().len(), 2);
    h.finish(&[]).await;
}

#[tokio::test]
async fn wait_returns_own_project_turn_end_and_times_out() {
    let h = harness("wait").await;
    let (other, _) = h
        .client
        .open_project(project_root("wait-other"))
        .await
        .unwrap();
    let foreign = h.client.create_session(other.id).await.unwrap().session.id;
    let sibling = h.client.create_session(h.project).await.unwrap().session.id;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let idle = h
        .client
        .wait(Some(cap.clone()), Vec::new(), None, 1)
        .await
        .unwrap()
        .unwrap();
    assert!(idle.timed_out && idle.lines.is_empty(), "{idle:?}");

    let refused = h
        .client
        .wait(Some(cap.clone()), Vec::new(), Some(foreign), 1)
        .await
        .unwrap();
    assert_eq!(code(refused), SurfaceErrorCode::NeedsGrant);

    let waiter = Client::connect(&h.daemon.data, "surface-waiter")
        .await
        .unwrap();
    let topics = vec!["session.turn.ended".to_owned()];
    let pending = tokio::spawn({
        let cap = cap.clone();
        async move { waiter.wait(Some(cap), topics, None, 20).await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let foreign_turn = h
        .client
        .start_turn(turn(foreign, AgentMode::Build, "finish"))
        .await
        .unwrap();
    let own_turn = h
        .client
        .start_turn(turn(sibling, AgentMode::Build, "finish"))
        .await
        .unwrap();
    let got = pending.await.unwrap().unwrap().unwrap();
    assert!(!got.timed_out);
    assert_eq!(
        got.lines,
        [format!(
            "session #{} turn #{} ended · completed · 12.3k in / 1.1k out",
            sibling.0, own_turn.0
        )],
        "foreign turn #{} must not show",
        foreign_turn.0
    );
    assert!(got.rev > idle.rev);
    h.finish(&[held]).await;
}

#[tokio::test]
async fn wait_budget_is_capped_at_55() {
    assert_eq!(client::wait_timeout(600), Duration::from_secs(65));
    assert_eq!(client::wait_timeout(55), Duration::from_secs(65));
    assert_eq!(client::wait_timeout(5), Duration::from_secs(30));
}
