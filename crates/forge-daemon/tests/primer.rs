#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{data_dir, scratch_base};
use forge_core::SessionId;
use forge_core::agent::{AgentMode, StartTurn};
use forge_core::engine::{Capabilities, EngineEvent, EngineKind, TurnEnd};
use forge_core::ipc::EngineInfo;
use forge_daemon::BusyCounter;
use forge_daemon::hub::EventHub;
use forge_daemon::turns::{
    DrivenTurn, LeadMcp, TurnDriver, TurnDriverError, TurnInterrupt, TurnService,
};
use forge_engines::backend::{BoxFuture, TurnRequest};
use forge_git::Checkpointer;
use forge_paths::fence::ProcessFence;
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

#[derive(Debug, Default)]
struct CaptureDriver {
    prompts: Mutex<Vec<String>>,
}

#[derive(Debug)]
struct NoInterrupt;

impl TurnInterrupt for NoInterrupt {
    fn interrupt(&self) {}
}

impl TurnDriver for CaptureDriver {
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
        _engine: EngineKind,
        req: TurnRequest,
    ) -> BoxFuture<'a, Result<DrivenTurn, TurnDriverError>> {
        Box::pin(async move {
            self.prompts.lock().unwrap().push(req.prompt);
            let (tx, rx) = mpsc::channel(4);
            tx.send(EngineEvent::Exited {
                outcome: TurnEnd::Completed { exit_code: Some(0) },
            })
            .await
            .unwrap();
            Ok(DrivenTurn {
                events: rx,
                interrupt: Arc::new(NoInterrupt),
            })
        })
    }
}

struct Rig {
    turns: TurnService,
    store: Arc<SqliteStore>,
    driver: Arc<CaptureDriver>,
    session: SessionId,
}

fn rig(name: &str, with_mcp: bool) -> Rig {
    let root: PathBuf = scratch_base().join(format!("primer-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let data = data_dir(&format!("primer-{name}"));
    let store = Arc::new(SqliteStore::open(&data.db_path()).unwrap());
    let driver = Arc::new(CaptureDriver::default());
    let hub = Arc::new(EventHub::new(store.clone(), 128));
    let fence = ProcessFence::for_data(&data).unwrap();
    let checkpointer =
        Checkpointer::new(fence, data.tmp_dir().unwrap().join("checkpoints")).unwrap();
    let turns = TurnService::new(
        store.clone(),
        hub,
        driver.clone(),
        checkpointer,
        BusyCounter::new(),
    );
    if with_mcp {
        turns.configure_lead_mcp(LeadMcp {
            exe: PathBuf::from("forge-test"),
            data_dir: data.root().to_path_buf(),
            max_wait_s: 55,
        });
    }
    let project = store.upsert_project(&root, "Primer Test").unwrap();
    let session = store.create_session(project.id, "primer").unwrap().id;
    Rig {
        turns,
        store,
        driver,
        session,
    }
}

async fn run_turn(rig: &Rig, prompt: &str) {
    let mut ended = rig.turns.turn_endings();
    rig.turns
        .start_turn(StartTurn {
            session: rig.session,
            prompt: prompt.to_owned(),
            mode: AgentMode::Build,
            engine: EngineKind::Claude,
            model: None,
            effort: None,
            attachments: Vec::new(),
            approves_plan: None,
            acp: None,
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), ended.changed())
        .await
        .expect("turn did not end")
        .unwrap();
}

#[tokio::test]
async fn primer_prefixed_once_when_mcp_attached() {
    let rig = rig("attached", true);
    run_turn(&rig, "do the thing").await;
    let prompts = rig.driver.prompts.lock().unwrap().clone();
    assert_eq!(prompts.len(), 1);
    assert!(
        prompts[0].starts_with("[forge] project \"Primer Test\""),
        "{}",
        prompts[0]
    );
    assert_eq!(prompts[0].matches("[forge] project").count(), 1);
    assert!(prompts[0].ends_with("do the thing"));
}

#[tokio::test]
async fn a_finished_turn_names_its_session_for_browser_cleanup() {
    let rig = rig("session-ending", false);
    let mut endings = rig.turns.session_turn_endings();
    run_turn(&rig, "do the thing").await;
    let ended = tokio::time::timeout(Duration::from_secs(5), endings.recv())
        .await
        .expect("a session ending")
        .expect("open channel");
    assert_eq!(ended, rig.session);
}

#[tokio::test]
async fn no_primer_without_mcp() {
    let rig = rig("detached", false);
    run_turn(&rig, "do the thing").await;
    let prompts = rig.driver.prompts.lock().unwrap().clone();
    assert!(!prompts[0].contains("[forge] project"), "{}", prompts[0]);
}

#[tokio::test]
async fn transcript_prompt_excludes_primer() {
    let rig = rig("transcript", true);
    run_turn(&rig, "do the thing").await;
    let events = rig.store.events_after(None, None, 100).unwrap();
    let started = events
        .iter()
        .find(|event| event.kind == "turn.started")
        .expect("turn started event");
    assert_eq!(started.payload["prompt"], "do the thing");
}
