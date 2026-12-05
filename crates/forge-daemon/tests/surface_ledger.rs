#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use common::harness::{Harness, code, harness, project_root, turn};
use common::{config, data_dir, start};
use forge_core::agent::AgentMode;
use forge_core::engine::{
    Capabilities, EngineEvent, EngineKind, EngineSessionId, ResumeToken, TokenUsage, TurnEnd,
};
use forge_core::ipc::EngineInfo;
use forge_core::ledger::Ledger;
use forge_core::surface::{SurfaceError, SurfaceErrorCode};
use forge_core::{SessionId, now_ms};
use forge_daemon::client::Client;
use forge_daemon::turns::{DrivenTurn, TurnDriver, TurnDriverError, TurnInterrupt};
use forge_engines::backend::{BoxFuture, TurnRequest};
use forge_store::{SqliteStore, Store};
use serde_json::{Value, json};
use tokio::sync::mpsc;

fn text(value: &Value) -> String {
    value["text"].as_str().unwrap().to_owned()
}

fn teach(result: Result<Value, SurfaceError>) -> String {
    match result {
        Ok(value) => format!("ok: {}", text(&value)),
        Err(err) => err.to_text(),
    }
}

async fn second_session(h: &Harness) -> SessionId {
    h.client.create_session(h.project).await.unwrap().session.id
}

fn side_store(h: &Harness) -> SqliteStore {
    SqliteStore::open(&h.daemon.data.db_path()).expect("second connection")
}

#[tokio::test]
async fn plan_mode_agent_patches_its_own_ledger() {
    let h = harness("ledger-plan").await;
    let planner = second_session(&h).await;
    let (cap, held) = h.agent(planner, AgentMode::Plan).await;

    let none = h
        .read(Some(&cap), "session.ledger", json!({}))
        .await
        .unwrap();
    assert!(
        text(&none).starts_with("ledger · none yet"),
        "{}",
        text(&none)
    );

    let (observed, patched) = tokio::join!(
        h.wait(Some(&cap), &["session.ledger.changed"], Some(planner), 10),
        async {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            h.act(
                Some(&cap),
                "session.ledger.patch",
                json!({
                    "goal": "Plan the tab strip fix",
                    "phase": "planning",
                    "next": "list the files",
                    "add_decisions": ["close goes through CloseView"],
                    "add_questions": ["keep the middle-click close?"],
                    "files": ["crates/forge-ui/src/tabs.rs"],
                }),
            )
            .await
            .unwrap()
        }
    );
    let observed = observed.unwrap();
    assert_eq!(
        observed.lines,
        [format!("session #{} ledger rev 1", planner.0)]
    );
    assert_eq!(
        text(&patched),
        format!(
            "ledger #{} rev 1 · phase planning · 1 decision, 1 open question",
            planner.0
        )
    );
    assert_eq!(patched["data"]["rev"], 1);

    let read = h
        .read(Some(&cap), "session.ledger", json!({}))
        .await
        .unwrap();
    let body = text(&read);
    let lines: Vec<&str> = body.lines().collect();
    assert!(lines[0].starts_with(&format!(
        "ledger · session #{} · rev 1 · updated ",
        planner.0
    )));
    assert_eq!(lines[1], "goal: Plan the tab strip fix");
    assert_eq!(lines[2], "phase: planning");
    assert_eq!(lines[3], "next: list the files");

    let other = second_session(&h).await;
    let refused = h
        .act(
            Some(&cap),
            "session.ledger.patch",
            json!({"session": other.0, "goal": "not mine"}),
        )
        .await;
    assert_eq!(code(refused), SurfaceErrorCode::NotAllowed);
    let theirs = h
        .read(Some(&cap), "session.ledger", json!({"session": other.0}))
        .await
        .unwrap();
    assert!(text(&theirs).starts_with("ledger · none yet"));
    h.finish(&[held]).await;
}

#[tokio::test]
async fn a_build_agent_cannot_patch_another_sessions_ledger_but_people_can() {
    let h = harness("ledger-others").await;
    let other = second_session(&h).await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let refused = h
        .act(
            Some(&cap),
            "session.ledger.patch",
            json!({"session": other.0, "goal": "overwrite"}),
        )
        .await;
    assert_eq!(code(refused), SurfaceErrorCode::NotAllowed);
    let by_person = h
        .act(
            None,
            "session.ledger.patch",
            json!({"session": other.0, "goal": "set by the user", "phase": "planning"}),
        )
        .await
        .unwrap();
    assert!(text(&by_person).contains("rev 1"));
    let seen = h
        .read(Some(&cap), "session.ledger", json!({"session": other.0}))
        .await
        .unwrap();
    assert!(text(&seen).contains("goal: set by the user"));
    h.finish(&[held]).await;
}

#[tokio::test]
async fn patch_with_an_old_rev_is_stale() {
    let h = harness("ledger-stale").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    h.act(
        Some(&cap),
        "session.ledger.patch",
        json!({"goal": "first", "next": "a"}),
    )
    .await
    .unwrap();
    h.act(
        Some(&cap),
        "session.ledger.patch",
        json!({"rev": 1, "next": "b"}),
    )
    .await
    .unwrap();
    let stale = h
        .act(
            Some(&cap),
            "session.ledger.patch",
            json!({"rev": 1, "goal": "overwrites nothing", "next": "c"}),
        )
        .await
        .unwrap_err();
    assert_eq!(stale.code, SurfaceErrorCode::Stale);
    assert_eq!(
        stale.to_text(),
        "stale: ledger is at rev 2; read session.ledger and patch again\nnext: forge_read(\"session.ledger\")"
    );
    let read = h
        .read(Some(&cap), "session.ledger", json!({}))
        .await
        .unwrap();
    assert!(text(&read).contains("goal: first\n"), "{}", text(&read));
    assert!(text(&read).contains("next: b"), "{}", text(&read));
    let without_rev = h
        .act(Some(&cap), "session.ledger.patch", json!({"next": "d"}))
        .await
        .unwrap();
    assert!(
        text(&without_rev).contains("rev 3"),
        "{}",
        text(&without_rev)
    );
    h.finish(&[held]).await;
}

#[tokio::test]
async fn phase_change_without_reason_teaches() {
    let h = harness("ledger-phase").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    h.act(
        Some(&cap),
        "session.ledger.patch",
        json!({"goal": "g", "phase": "planning"}),
    )
    .await
    .unwrap();
    let err = h
        .act(
            Some(&cap),
            "session.ledger.patch",
            json!({"phase": "implementing", "next": "must not stick"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, SurfaceErrorCode::BadInput);
    assert_eq!(
        err.to_text(),
        "bad_input: a phase change needs a reason\nnext: forge_do(\"session.ledger.patch\", {\"phase\": \"testing\", \"reason\": \"why it changed\"})"
    );
    let read = h
        .read(Some(&cap), "session.ledger", json!({}))
        .await
        .unwrap();
    assert!(!text(&read).contains("must not stick"), "{}", text(&read));
    assert_eq!(read["data"]["rev"], 1);
    let ok = h
        .act(
            Some(&cap),
            "session.ledger.patch",
            json!({"phase": "implementing", "reason": "plan agreed"}),
        )
        .await
        .unwrap();
    assert!(text(&ok).contains("phase implementing"), "{}", text(&ok));
    h.finish(&[held]).await;
}

#[tokio::test]
async fn ledger_is_deleted_with_the_session() {
    let h = harness("ledger-delete").await;
    let doomed = second_session(&h).await;
    h.act(
        None,
        "session.ledger.patch",
        json!({"session": doomed.0, "goal": "short lived"}),
    )
    .await
    .unwrap();
    let store = side_store(&h);
    assert!(store.ledger(doomed).unwrap().is_some());
    h.act(None, "session.delete", json!({"session": doomed.0}))
        .await
        .unwrap();
    assert!(store.ledger(doomed).unwrap().is_none());
    let gone = h
        .read(None, "session.ledger", json!({"session": doomed.0}))
        .await;
    assert_eq!(code(gone), SurfaceErrorCode::NotFound);
    h.finish(&[]).await;
}

#[tokio::test]
async fn a_stored_ledger_is_clamped_on_read() {
    let h = harness("ledger-clamp").await;
    let store = side_store(&h);
    let doc = Ledger {
        goal: "g".repeat(2_000),
        phase: "p".into(),
        decisions: (0..60).map(|n| format!("d{n}")).collect(),
        ..Ledger::default()
    };
    store
        .put_ledger(
            h.session,
            None,
            &serde_json::to_string(&doc).unwrap(),
            now_ms(),
        )
        .unwrap()
        .unwrap();
    let read = h
        .read(None, "session.ledger", json!({"session": h.session.0}))
        .await
        .unwrap();
    assert!(read["data"]["goal"].as_str().unwrap().chars().count() <= 300);
    let decisions = read["data"]["decisions"].as_array().unwrap();
    assert_eq!(decisions.len(), 30);
    assert_eq!(decisions[29], "d59");
    assert!(text(&read).len() <= 3_200, "{}", text(&read).len());
    h.finish(&[]).await;
}

#[tokio::test]
async fn context_reports_unknown_for_engines_without_sizes() {
    let h = harness("ledger-context").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let read = h
        .read(Some(&cap), "session.context", json!({}))
        .await
        .unwrap();
    let body = text(&read);
    assert!(
        body.starts_with(&format!(
            "context · session #{} · claude · window unknown\n",
            h.session.0
        )),
        "{body}"
    );
    assert!(
        body.contains("context unknown (this engine does not report context)"),
        "{body}"
    );
    assert!(body.contains("no compaction yet · no ledger · compaction pending: no"));
    assert!(body.contains("compact at 70% (setting session.compact_at)"));
    assert_eq!(read["data"]["used"], Value::Null);
    assert_eq!(read["data"]["compact_at_pct"], 70);

    let store = side_store(&h);
    store
        .put_setting(0, "session.compact_at", Some("60"), None, "user", now_ms())
        .unwrap()
        .unwrap();
    store
        .put_setting(
            h.project.0,
            "session.compact_at",
            Some("50"),
            None,
            "user",
            now_ms(),
        )
        .unwrap()
        .unwrap();
    store
        .set_seed(h.session, "seed", true, None, now_ms())
        .unwrap();
    store.set_context_epoch(h.session, 1).unwrap();
    h.act(Some(&cap), "session.ledger.patch", json!({"goal": "g"}))
        .await
        .unwrap();
    let again = h
        .read(Some(&cap), "session.context", json!({}))
        .await
        .unwrap();
    let body = text(&again);
    assert!(body.contains("compact at 50%"), "{body}");
    assert!(
        body.contains("since compaction at turn 1 · ledger rev 1 · compaction pending: yes"),
        "{body}"
    );
    h.finish(&[held]).await;
}

#[derive(Debug, Default)]
struct Sized;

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

impl TurnDriver for Sized {
    fn engines<'a>(&'a self) -> BoxFuture<'a, Vec<EngineInfo>> {
        Box::pin(async move {
            vec![EngineInfo {
                kind: EngineKind::Claude,
                command: "fake".into(),
                installed: true,
                version: Some("1".into()),
                capabilities: Capabilities {
                    streaming_text: true,
                    thinking: false,
                    tool_calls: false,
                    usage: true,
                    exact_cost: false,
                    resume: true,
                    plan_usage: false,
                    effort: false,
                },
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
        _req: TurnRequest,
    ) -> BoxFuture<'a, Result<DrivenTurn, TurnDriverError>> {
        Box::pin(async move {
            let (tx, rx) = mpsc::channel(16);
            let events = [
                EngineEvent::SessionStarted {
                    engine,
                    session_id: EngineSessionId::new("engine-0"),
                    resume: Some(ResumeToken::new("resume-0")),
                    model: None,
                },
                EngineEvent::ContextUsed {
                    tokens: 100_000,
                    window: Some(200_000),
                },
                EngineEvent::ContextUsed {
                    tokens: 141_000,
                    window: Some(200_000),
                },
                EngineEvent::Usage {
                    usage: TokenUsage {
                        input_tokens: Some(12_345),
                        output_tokens: Some(3_200),
                        ..TokenUsage::default()
                    },
                },
                EngineEvent::Exited {
                    outcome: TurnEnd::Completed { exit_code: Some(0) },
                },
            ];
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

#[tokio::test]
async fn context_used_events_are_kept_and_read_back() {
    let data = data_dir("surface-ledger-sized");
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("sqlite store"));
    let mut cfg = config(&data);
    cfg.turn_driver = Some(Arc::new(Sized));
    let daemon = start(cfg, store).await;
    let client = Client::connect(&daemon.data, "surface-test").await.unwrap();
    let (project, _) = client
        .open_project(project_root("ledger-sized"))
        .await
        .unwrap();
    let session = client.create_session(project.id).await.unwrap().session.id;
    client
        .start_turn(turn(session, AgentMode::Build, "measure"))
        .await
        .unwrap();
    let mut body = String::new();
    for _ in 0..100 {
        let out = client
            .read(None, "session.context", json!({"session": session.0}))
            .await
            .unwrap()
            .unwrap();
        body = out.text;
        if body.contains("141k in context (70%) · 3.2k out") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(
        body.contains("last turn #1: 141k in context (70%) · 3.2k out"),
        "{body}"
    );
    assert!(body.contains("window 200k"), "{body}");
    assert!(body.contains("over it now"), "{body}");
    assert!(body.contains("recent: #1 141k"), "{body}");
    daemon.stop().await.unwrap();
}

#[tokio::test]
async fn ledger_errors_teach() {
    let h = harness("ledger-errors").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let other = second_session(&h).await;
    let (other_project, _) = h
        .client
        .open_project(project_root("ledger-elsewhere"))
        .await
        .unwrap();
    let foreign = h
        .client
        .create_session(other_project.id)
        .await
        .unwrap()
        .session
        .id;
    h.act(
        Some(&cap),
        "session.ledger.patch",
        json!({"goal": "g", "phase": "planning"}),
    )
    .await
    .unwrap();

    let texts = [
        teach(
            h.act(
                Some(&cap),
                "session.ledger.patch",
                json!({"rev": 0, "goal": "late"}),
            )
            .await,
        ),
        teach(
            h.act(
                Some(&cap),
                "session.ledger.patch",
                json!({"phase": "testing"}),
            )
            .await,
        ),
        teach(
            h.act(
                Some(&cap),
                "session.ledger.patch",
                json!({"resolve_questions": [3]}),
            )
            .await,
        ),
        teach(
            h.act(Some(&cap), "session.ledger.patch", json!({"rev": 1}))
                .await,
        ),
        teach(
            h.act(
                Some(&cap),
                "session.ledger.patch",
                json!({"session": other.0, "goal": "not mine"}),
            )
            .await,
        ),
        teach(
            h.act(
                Some(&cap),
                "session.ledger.patch",
                json!({"session": 999, "goal": "nobody"}),
            )
            .await,
        ),
        teach(
            h.read(Some(&cap), "session.ledger", json!({"session": foreign.0}))
                .await,
        ),
        teach(
            h.read(Some(&cap), "session.context", json!({"session": 999}))
                .await,
        ),
        teach(h.read(None, "session.ledger", json!({})).await),
        teach(
            h.act(
                Some(&cap),
                "session.ledger.patch",
                json!({"goal": "x".repeat(301)}),
            )
            .await,
        ),
    ];
    insta::assert_snapshot!(texts.join("\n---\n"));
    h.finish(&[held]).await;
}
