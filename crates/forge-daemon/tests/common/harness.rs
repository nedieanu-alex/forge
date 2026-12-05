use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use forge_core::agent::{AgentMode, StartTurn, TurnId};
use forge_core::engine::{
    Capabilities, EngineEvent, EngineKind, EngineSessionId, ResumeToken, TokenUsage, TurnEnd,
};
use forge_core::hydra::McpCap;
use forge_core::ipc::EngineInfo;
use forge_core::surface::{SurfaceError, SurfaceErrorCode, WaitOutcome};
use forge_core::{ProjectId, SessionId};
use forge_daemon::client::Client;
use forge_daemon::turns::{DrivenTurn, TurnDriver, TurnDriverError, TurnInterrupt};
use forge_engines::backend::{BoxFuture, TurnRequest};
use forge_store::SqliteStore;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::{Running, config, data_dir, scratch_base, start};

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
pub struct Recorder {
    pub requests: Mutex<Vec<TurnRequest>>,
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

pub struct Harness {
    pub daemon: Running,
    pub client: Client,
    pub driver: Arc<Recorder>,
    pub project: ProjectId,
    pub session: SessionId,
}

pub fn project_root(name: &str) -> PathBuf {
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

pub async fn harness(name: &str) -> Harness {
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

pub fn turn(session: SessionId, mode: AgentMode, prompt: &str) -> StartTurn {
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
    pub async fn agent(&self, session: SessionId, mode: AgentMode) -> (McpCap, TurnId) {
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

    pub async fn act(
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

    pub async fn read(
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

    pub async fn wait(
        &self,
        cap: Option<&McpCap>,
        topics: &[&str],
        session: Option<SessionId>,
        budget_s: u32,
    ) -> Result<WaitOutcome, SurfaceError> {
        self.client
            .wait(
                cap.cloned(),
                topics.iter().map(|topic| (*topic).to_owned()).collect(),
                session,
                budget_s,
            )
            .await
            .unwrap()
    }

    pub async fn finish(self, turns: &[TurnId]) {
        for turn_id in turns {
            self.client.interrupt_turn(*turn_id).await.unwrap();
        }
        self.daemon.stop().await.unwrap();
    }
}

pub fn code<T: std::fmt::Debug>(result: Result<T, SurfaceError>) -> SurfaceErrorCode {
    result.expect_err("expected a surface error").code
}

pub fn row_ids(value: &Value) -> Vec<i64> {
    value["data"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_i64().unwrap())
        .collect()
}
