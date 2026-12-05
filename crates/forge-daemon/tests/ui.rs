#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg_attr(not(feature = "dev-ui-drive"), allow(dead_code))]

mod common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::{config, data_dir, scratch_base, start};
use forge_core::agent::{AgentMode, StartTurn, TurnId};
use forge_core::engine::{
    Capabilities, EngineEvent, EngineKind, EngineSessionId, ResumeToken, TurnEnd,
};
use forge_core::hydra::McpCap;
use forge_core::ipc::EngineInfo;
use forge_core::ui_drive::{ActReport, Hit, UiError, UiReply, UiRequest};
use forge_core::{ProjectId, SessionId};
use forge_daemon::client::Client;
use forge_daemon::turns::{DrivenTurn, TurnDriver, TurnDriverError, TurnInterrupt};
use forge_engines::backend::{BoxFuture, TurnRequest};
use forge_store::SqliteStore;
use tokio::sync::mpsc;

const CAPS: Capabilities = Capabilities {
    streaming_text: true,
    thinking: false,
    tool_calls: false,
    usage: false,
    exact_cost: false,
    resume: true,
    plan_usage: false,
    effort: false,
};

#[derive(Debug, Default)]
struct Recorder {
    requests: Mutex<Vec<TurnRequest>>,
    gate: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
    entered: tokio::sync::Notify,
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
        _project: &'a std::path::Path,
        engine: EngineKind,
        req: TurnRequest,
    ) -> BoxFuture<'a, Result<DrivenTurn, TurnDriverError>> {
        Box::pin(async move {
            let gate = self.gate.lock().unwrap().take();
            if let Some(gate) = gate {
                self.entered.notify_one();
                let _ = gate.await;
            }
            self.requests.lock().unwrap().push(req);
            let (tx, rx) = mpsc::channel(16);
            let _ = tx
                .send(EngineEvent::SessionStarted {
                    engine,
                    session_id: EngineSessionId::new("engine-0"),
                    resume: Some(ResumeToken::new("resume-0")),
                    model: None,
                })
                .await;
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

async fn harness(name: &str, ui_env: Option<&str>) -> Harness {
    harness_scoped(name, ui_env, true).await
}

async fn harness_scoped(name: &str, ui_env: Option<&str>, is_forge: bool) -> Harness {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let data = data_dir(&format!("ui-{name}"));
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("sqlite store"));
    let driver = Arc::new(Recorder::default());
    let root: PathBuf = scratch_base().join(format!(
        "daemon-ui-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut cfg = config(&data);
    cfg.turn_driver = Some(driver.clone());
    cfg.ui_access_env = ui_env.map(str::to_owned);
    cfg.ui_forge_root = Some(if is_forge {
        root.clone()
    } else {
        scratch_base()
    });
    let daemon = start(cfg, store).await;
    let client = Client::connect(&daemon.data, "ui-test").await.unwrap();
    let (project, _) = client.open_project(root).await.unwrap();
    let session = client.create_session(project.id).await.unwrap();
    Harness {
        daemon,
        client,
        driver,
        project: project.id,
        session: session.session.id,
    }
}

impl Harness {
    async fn agent(&self, mode: AgentMode) -> (McpCap, TurnId) {
        let turn = self
            .client
            .start_turn(turn_in(self.session, mode))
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
        (cap, turn)
    }

    async fn host(&self) -> Client {
        let host = Client::connect(&self.daemon.data, "ui-host").await.unwrap();
        host.ui_host().await.unwrap();
        host
    }

    async fn finish(self, turns: &[TurnId]) {
        for turn in turns {
            self.client.interrupt_turn(*turn).await.unwrap();
        }
        self.daemon.stop().await.unwrap();
    }
}

fn turn_in(session: SessionId, mode: AgentMode) -> StartTurn {
    StartTurn {
        session,
        prompt: "hold the turn open".into(),
        mode,
        engine: EngineKind::Claude,
        model: None,
        effort: None,
        attachments: Vec::new(),
        approves_plan: None,
        acp: None,
    }
}

fn snapshot() -> UiRequest {
    UiRequest::Snapshot {
        root: None,
        depth: None,
        interactive_only: false,
    }
}

fn click() -> UiRequest {
    UiRequest::Click {
        target: "title_bar".parse().unwrap(),
        double: false,
        secondary: false,
    }
}

fn snapshot_reply(text: &str) -> UiReply {
    UiReply::Snapshot {
        text: text.into(),
        generation: 1,
    }
}

fn act_reply() -> UiReply {
    UiReply::Acted(ActReport {
        hit: Hit::Target,
        focus: None,
        changes: Vec::new(),
        more_changes: 0,
        notices: Vec::new(),
        declared: None,
        ran: Vec::new(),
        settled: true,
        settled_ms: 3,
    })
}

#[cfg(not(feature = "dev-ui-drive"))]
#[tokio::test]
async fn ui_scope_is_none_in_a_normal_build_whatever_is_configured() {
    let h = harness("normal-build", Some("drive")).await;
    let (cap, turn) = h.agent(AgentMode::Build).await;
    let _host = h.host().await;
    let refused = h.client.ui(Some(cap), snapshot()).await.unwrap();
    assert!(
        matches!(refused, Err(UiError::NotAllowed(_))),
        "{refused:?}"
    );
    h.finish(&[turn]).await;
}

#[tokio::test]
async fn ui_call_without_a_turn_capability_is_refused() {
    let h = harness("no-cap", None).await;
    let refused = h.client.ui(None, snapshot()).await.unwrap();
    assert!(
        matches!(refused, Err(UiError::NotAllowed(_))),
        "{refused:?}"
    );
    h.finish(&[]).await;
}

#[cfg(feature = "dev-ui-drive")]
mod dev_build {
    use super::*;
    use forge_core::Topic;
    use forge_core::ui_drive::UiCall;
    use std::time::Duration;

    #[tokio::test]
    async fn ui_call_without_window_answers_no_window() {
        let h = harness("no-window", Some("drive")).await;
        let (cap, turn) = h.agent(AgentMode::Build).await;
        let answer = h.client.ui(Some(cap), snapshot()).await.unwrap();
        assert_eq!(answer, Err(UiError::NoWindow));
        h.finish(&[turn]).await;
    }

    #[tokio::test]
    async fn other_projects_get_no_ui_access() {
        let h = harness_scoped("other-project", Some("drive"), false).await;
        let (cap, turn) = h.agent(AgentMode::Build).await;
        let _host = h.host().await;
        let refused = h.client.ui(Some(cap), snapshot()).await.unwrap();
        assert!(
            matches!(refused, Err(UiError::NotAllowed(_))),
            "{refused:?}"
        );
        h.finish(&[turn]).await;
    }

    #[tokio::test]
    async fn ui_call_round_trips_through_host() {
        let h = harness("round-trip", Some("drive")).await;
        let (cap, turn) = h.agent(AgentMode::Build).await;
        let mut host = h.host().await;
        let (answer, ()) = tokio::join!(h.client.ui(Some(cap), snapshot()), async {
            let (_, call, pushed) = host.next_ui_call().await.unwrap();
            assert_eq!(pushed.request, snapshot());
            host.ui_answer(call, Ok(snapshot_reply("window text")))
                .await
                .unwrap();
        });
        assert_eq!(answer.unwrap(), Ok(snapshot_reply("window text")));
        h.finish(&[turn]).await;
    }

    #[tokio::test]
    async fn read_scope_cannot_drive() {
        let h = harness("read-scope", Some("read")).await;
        let (cap, turn) = h.agent(AgentMode::Build).await;
        let _host = h.host().await;
        let refused = h.client.ui(Some(cap.clone()), click()).await.unwrap();
        assert!(
            matches!(refused, Err(UiError::NotAllowed(_))),
            "{refused:?}"
        );
        h.finish(&[turn]).await;
    }

    #[tokio::test]
    async fn plan_turns_get_at_most_read() {
        let h = harness("plan-read", Some("drive")).await;
        let (cap, turn) = h.agent(AgentMode::Plan).await;
        let _host = h.host().await;
        let refused = h.client.ui(Some(cap), click()).await.unwrap();
        assert!(
            matches!(refused, Err(UiError::NotAllowed(_))),
            "{refused:?}"
        );
        h.finish(&[turn]).await;
    }

    #[tokio::test]
    async fn invalid_requests_are_refused_before_the_window_sees_them() {
        let h = harness("validate", Some("drive")).await;
        let (cap, turn) = h.agent(AgentMode::Build).await;
        let _host = h.host().await;
        let long = UiRequest::Type {
            target: None,
            text: "x".repeat(forge_core::ui_drive::MAX_TYPED_TEXT + 1),
            submit: false,
        };
        let refused = h.client.ui(Some(cap), long).await.unwrap();
        assert!(matches!(refused, Err(UiError::Bad(_))), "{refused:?}");
        h.finish(&[turn]).await;
    }

    #[tokio::test]
    async fn call_carries_the_caps_project() {
        let h = harness("project", Some("drive")).await;
        let (cap, turn) = h.agent(AgentMode::Build).await;
        let mut host = h.host().await;
        let (_, pushed) = tokio::join!(h.client.ui(Some(cap), snapshot()), async {
            let (_, call, pushed): (_, _, UiCall) = host.next_ui_call().await.unwrap();
            host.ui_answer(call, Ok(snapshot_reply("ok")))
                .await
                .unwrap();
            pushed
        });
        assert_eq!(pushed.project, Some(h.project));
        h.finish(&[turn]).await;
    }

    #[tokio::test]
    async fn user_actions_during_a_call_fill_ran() {
        let h = harness("ran", Some("drive")).await;
        let (cap, turn) = h.agent(AgentMode::Build).await;
        let mut host = h.host().await;
        let (answer, ()) = tokio::join!(h.client.ui(Some(cap), click()), async {
            let (_, call, _) = host.next_ui_call().await.unwrap();
            h.client.create_session(h.project).await.unwrap();
            host.ui_answer(call, Ok(act_reply())).await.unwrap();
        });
        let Ok(UiReply::Acted(report)) = answer.unwrap() else {
            panic!("expected an act report");
        };
        assert_eq!(report.ran, ["session.create"]);
        h.finish(&[turn]).await;
    }

    #[tokio::test]
    async fn ran_is_recorded_at_dispatch_for_slow_actions() {
        let h = harness("ran-slow", Some("drive")).await;
        let (cap, turn) = h.agent(AgentMode::Build).await;
        let other = h.client.create_session(h.project).await.unwrap();
        let (release, gate) = tokio::sync::oneshot::channel();
        *h.driver.gate.lock().unwrap() = Some(gate);
        let mut host = h.host().await;
        let sender = Client::connect(&h.daemon.data, "ui-slow-send")
            .await
            .unwrap();
        let (answer, slow_turn) = tokio::join!(h.client.ui(Some(cap), click()), async {
            let (_, call, _) = host.next_ui_call().await.unwrap();
            let send = tokio::spawn(async move {
                sender
                    .start_turn(turn_in(other.session.id, AgentMode::Build))
                    .await
            });
            h.driver.entered.notified().await;
            host.ui_answer(call, Ok(act_reply())).await.unwrap();
            let _ = release.send(());
            send.await.unwrap().unwrap()
        });
        let Ok(UiReply::Acted(report)) = answer.unwrap() else {
            panic!("expected an act report");
        };
        assert_eq!(report.ran, ["session.send"]);
        h.finish(&[turn, slow_turn]).await;
    }

    #[tokio::test]
    async fn ui_step_event_is_published_without_typed_text() {
        let h = harness("ui-step", Some("drive")).await;
        let (cap, turn) = h.agent(AgentMode::Build).await;
        let mut watcher = Client::connect(&h.daemon.data, "ui-step-watch")
            .await
            .unwrap();
        watcher
            .subscribe(None, Some(Topic::project(h.project)))
            .await
            .unwrap();
        let mut host = h.host().await;
        let typed = UiRequest::Type {
            target: None,
            text: "hunter2-typed-secret".into(),
            submit: true,
        };
        let (answer, ()) = tokio::join!(h.client.ui(Some(cap), typed), async {
            let (_, call, _) = host.next_ui_call().await.unwrap();
            host.ui_answer(call, Ok(act_reply())).await.unwrap();
        });
        assert!(answer.unwrap().is_ok());
        let step = loop {
            let (_, event) = tokio::time::timeout(Duration::from_secs(10), watcher.next_event())
                .await
                .expect("a ui.step event in time")
                .unwrap();
            if event.kind == "ui.step" {
                break event;
            }
        };
        assert_eq!(step.payload["tool"], "forge_ui_type");
        assert_eq!(step.payload["outcome"], "ok");
        assert_eq!(step.payload["session"], h.session.0);
        assert!(
            !step.payload.to_string().contains("hunter2"),
            "{}",
            step.payload
        );
        h.finish(&[turn]).await;
    }

    #[tokio::test]
    async fn host_disconnect_fails_pending_calls() {
        let h = harness("disconnect", Some("drive")).await;
        let (cap, turn) = h.agent(AgentMode::Build).await;
        let mut host = h.host().await;
        let (answer, ()) = tokio::join!(h.client.ui(Some(cap), snapshot()), async {
            host.next_ui_call().await.unwrap();
            drop(host);
        });
        assert_eq!(answer.unwrap(), Err(UiError::NoWindow));
        h.finish(&[turn]).await;
    }
}
