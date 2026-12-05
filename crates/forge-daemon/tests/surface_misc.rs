#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::harness::{code, project_root, turn};
use common::{Running, config, data_dir, start};
use forge_browser::service::{BrowserService, BrowserServiceConfig};
use forge_browser::{FakeCdp, NoSignIns};
use forge_core::agent::{AgentMode, SessionPatch, SessionSettings};
use forge_core::browser::{BrowserCall, BrowserPush, HttpUrl, TabId, TabOwner};
use forge_core::engine::{
    Capabilities, EngineEvent, EngineKind, EngineSessionId, ResumeToken, TokenUsage, TurnEnd,
};
use forge_core::hydra::{
    CreateHead, HeadCall, HeadId, HeadReply, McpCap, RecipeId, RoleId, WaitHeads, WaitMode,
};
use forge_core::ipc::EngineInfo;
use forge_core::ipc_browser::{BrowserRequest, BrowserServiceReply};
use forge_core::surface::{SurfaceError, SurfaceErrorCode};
use forge_core::{ProjectId, SessionId};
use forge_daemon::browser_wire::BrowserFactory;
use forge_daemon::client::Client;
use forge_daemon::turns::{DrivenTurn, TurnDriver, TurnDriverError, TurnInterrupt};
use forge_engines::backend::{BoxFuture, TurnRequest};
use forge_store::{SqliteStore, Store};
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
struct Driver {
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

impl TurnDriver for Driver {
    fn engines<'a>(&'a self) -> BoxFuture<'a, Vec<EngineInfo>> {
        Box::pin(async move {
            [EngineKind::Claude, EngineKind::Codex]
                .into_iter()
                .map(|kind| EngineInfo {
                    kind,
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
        project: &'a Path,
        engine: EngineKind,
        req: TurnRequest,
    ) -> BoxFuture<'a, Result<DrivenTurn, TurnDriverError>> {
        Box::pin(async move {
            let hold = req.prompt.contains("hold");
            if req.prompt.contains("write-file") {
                std::fs::write(project.join("head-note.txt"), "from the head\n").unwrap();
            }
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
                    usage: TokenUsage::default(),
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

struct Factory {
    fake: Arc<FakeCdp>,
}

impl std::fmt::Debug for Factory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Factory").finish_non_exhaustive()
    }
}

impl BrowserFactory for Factory {
    fn build(&self, config: BrowserServiceConfig) -> BrowserService {
        BrowserService::with_cdp(config, self.fake.clone(), Arc::new(NoSignIns))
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

struct Rig {
    daemon: Running,
    client: Client,
    driver: Arc<Driver>,
    project: ProjectId,
    leads: Vec<SessionId>,
}

impl Rig {
    async fn new(name: &str, sessions: usize) -> Rig {
        let root = project_root(name);
        git(&root, &["init", "-b", "main"]);
        std::fs::write(root.join("base.txt"), "base").unwrap();
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "base"]);
        let data = data_dir(&format!("misc-{name}"));
        let store = Arc::new(SqliteStore::open(&data.db_path()).unwrap());
        let project = store.upsert_project(&root, name).unwrap();
        let mut leads = Vec::new();
        for n in 0..sessions {
            let session = store
                .create_session(project.id, &format!("lead {n}"))
                .unwrap();
            let settings = SessionSettings {
                pair: Some(RecipeId::try_from("opus-codex").unwrap()),
                ..SessionSettings::default()
            };
            store
                .update_session(
                    session.id,
                    &SessionPatch {
                        title: None,
                        settings: Some(settings),
                    },
                )
                .unwrap();
            leads.push(session.id);
        }
        let driver = Arc::new(Driver::default());
        let fake = Arc::new(FakeCdp::new());
        let mut cfg = config(&data);
        cfg.turn_driver = Some(driver.clone());
        cfg.browser_factory = Some(Arc::new(Factory { fake: fake.clone() }));
        let daemon = start(cfg, store).await;
        let client = Client::connect(&daemon.data, "surface-misc").await.unwrap();
        client.open_project(root.clone()).await.unwrap();
        let mut window = Client::connect(&daemon.data, "surface-misc-window")
            .await
            .unwrap();
        let hosted = window
            .browser(None, BrowserRequest::HostViews)
            .await
            .unwrap();
        assert!(matches!(
            hosted.result,
            Ok(BrowserServiceReply::Subscribed { .. })
        ));
        tokio::spawn(async move {
            while let Ok((_, tab, push)) = window.next_browser_event().await {
                if let BrowserPush::OpenView { url, .. } = &push {
                    let target = format!("view-{}", tab.0);
                    fake.respond_for(
                        "Target.getTargets",
                        json!({"targetInfos": [{"targetId": target, "type": "page", "url": url}]}),
                    );
                    fake.respond_for("Target.attachToTarget", json!({"sessionId": target}));
                }
            }
        });
        Rig {
            daemon,
            client,
            driver,
            project: project.id,
            leads,
        }
    }

    async fn agent(&self, session: SessionId, mode: AgentMode) -> McpCap {
        self.client
            .start_turn(turn(session, mode, "hold the turn open"))
            .await
            .unwrap();
        self.driver
            .requests
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find_map(|req| req.mcp.as_ref().map(|mcp| mcp.cap.clone()))
            .expect("turn has an MCP cap")
    }

    async fn act(&self, cap: &McpCap, action: &str, input: Value) -> Result<Value, SurfaceError> {
        self.client
            .act(Some(cap.clone()), action, input)
            .await
            .unwrap()
            .map(|out| json!({"text": out.text, "data": out.data}))
    }

    async fn read(
        &self,
        cap: &McpCap,
        resource: &str,
        params: Value,
    ) -> Result<Value, SurfaceError> {
        self.client
            .read(Some(cap.clone()), resource, params)
            .await
            .unwrap()
            .map(|out| json!({"text": out.text, "data": out.data}))
    }

    async fn head_for(&self, cap: &McpCap) -> HeadId {
        let created = self
            .client
            .heads(
                Some(cap.clone()),
                None,
                HeadCall::Create(CreateHead {
                    role: RoleId::try_from("worker").unwrap(),
                    brief: "write-file".to_owned(),
                    name: None,
                }),
            )
            .await
            .unwrap();
        let HeadReply::Created(row) = created else {
            panic!("unexpected create reply: {created:?}");
        };
        let waited = self
            .client
            .heads(
                Some(cap.clone()),
                None,
                HeadCall::Wait(WaitHeads {
                    ids: Some(vec![row.id]),
                    mode: WaitMode::All,
                    budget_s: Some(55),
                }),
            )
            .await
            .unwrap();
        let HeadReply::Waited(result) = waited else {
            panic!("unexpected wait reply: {waited:?}");
        };
        assert!(!result.timed_out, "{result:?}");
        row.id
    }

    async fn tab(&self, cap: Option<&McpCap>, user: bool) -> TabId {
        if user {
            let opened = self
                .client
                .browser(
                    cap.cloned(),
                    BrowserRequest::OpenUserTab {
                        project: self.project,
                        url: None,
                    },
                )
                .await
                .unwrap();
            let Ok(BrowserServiceReply::Tab { tab }) = opened.result else {
                panic!("unexpected open reply: {opened:?}");
            };
            return tab;
        }
        let url = HttpUrl::new("https://example.com/").unwrap();
        let reply = self
            .client
            .browser(
                cap.cloned(),
                BrowserRequest::AgentCall {
                    call: Box::new(BrowserCall::Navigate { url }),
                },
            )
            .await
            .unwrap();
        assert!(reply.result.is_ok(), "{reply:?}");
        let view = self.client.browser_view(self.project).await.unwrap();
        view.tabs
            .iter()
            .filter(|tab| matches!(tab.owner, TabOwner::Agent { .. }))
            .map(|tab| tab.id)
            .max()
            .expect("an agent tab")
    }

    async fn finish(self) {
        self.daemon.stop().await.unwrap();
    }
}

async fn eventually_text(rig: &Rig, cap: &McpCap, resource: &str, needle: &str) -> String {
    for _ in 0..200 {
        let out = rig.read(cap, resource, json!({})).await.unwrap();
        let text = out["text"].as_str().unwrap().to_owned();
        if text.contains(needle) {
            return text;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("`{needle}` never appeared in {resource}");
}

#[tokio::test]
async fn index_status_and_refresh_through_tools() {
    let rig = Rig::new("index", 2).await;
    let cap = rig.agent(rig.leads[0], AgentMode::Build).await;

    let status = eventually_text(&rig, &cap, "index.status", "not installed").await;
    assert!(status.starts_with("index.status · no backend"), "{status}");
    assert!(
        status.contains(&format!("project {}:", rig.project.0)),
        "{status}"
    );
    assert!(status.contains("Settings > Code index"), "{status}");

    let refreshed = rig.act(&cap, "index.refresh", json!({"full": true})).await;
    let err = refreshed.expect_err("refresh without a backend is refused");
    assert_eq!(err.code, SurfaceErrorCode::Unavailable, "{err:?}");
    assert!(
        err.next
            .as_deref()
            .unwrap_or("")
            .contains("Settings > Code index"),
        "{err:?}"
    );
    let after = rig.read(&cap, "index.status", json!({})).await.unwrap();
    assert!(
        after["text"].as_str().unwrap().contains("not installed"),
        "refresh never installs anything: {after}"
    );
    let rows = after["data"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "only the caller's project: {after}");

    let other = rig
        .read(&cap, "index.status", json!({"project": rig.project.0 + 9}))
        .await;
    assert_eq!(code(other), SurfaceErrorCode::NeedsGrant);

    let plan = rig.agent(rig.leads[1], AgentMode::Plan).await;
    let denied = rig.act(&plan, "index.refresh", json!({})).await;
    assert_eq!(code(denied), SurfaceErrorCode::NotAllowed);
    rig.finish().await;
}

#[tokio::test]
async fn lead_reads_its_heads_diff_and_head_transcript() {
    let rig = Rig::new("head-diff", 1).await;
    let cap = rig.agent(rig.leads[0], AgentMode::Build).await;
    let head = rig.head_for(&cap).await;

    let diff = rig
        .read(&cap, "head.diff", json!({"head": head.0}))
        .await
        .expect("a lead reads its own head's diff");
    let text = diff["text"].as_str().unwrap();
    assert!(text.starts_with(&format!("head #{} · ", head.0)), "{text}");
    assert!(text.contains("head-note.txt"), "{text}");
    assert!(text.len() <= 3_200, "{}", text.len());

    let named = rig
        .read(
            &cap,
            "head.diff",
            json!({"head": head.0, "lead": rig.leads[0].0, "format": "json"}),
        )
        .await
        .expect("naming yourself as the lead is fine");
    assert_eq!(named["data"]["head"], head.0);
    rig.finish().await;
}

#[tokio::test]
async fn head_diff_of_another_leads_head_is_not_found() {
    let rig = Rig::new("head-other", 2).await;
    let cap_a = rig.agent(rig.leads[0], AgentMode::Build).await;
    let head = rig.head_for(&cap_a).await;
    let cap_b = rig.agent(rig.leads[1], AgentMode::Build).await;

    let other = rig.read(&cap_b, "head.diff", json!({"head": head.0})).await;
    assert_eq!(code(other), SurfaceErrorCode::NotFound);
    let named = rig
        .read(
            &cap_b,
            "head.diff",
            json!({"head": head.0, "lead": rig.leads[0].0}),
        )
        .await;
    assert_eq!(code(named), SurfaceErrorCode::NotFound);
    let missing = rig
        .read(&cap_a, "head.diff", json!({"head": head.0 + 100}))
        .await;
    assert_eq!(code(missing), SurfaceErrorCode::NotFound);
    rig.read(&cap_a, "head.diff", json!({"head": head.0}))
        .await
        .expect("the owner still reads it");
    rig.finish().await;
}

#[tokio::test]
async fn browser_tabs_list_owner_and_close_only_own_tab() {
    let rig = Rig::new("tabs", 2).await;
    let cap_a = rig.agent(rig.leads[0], AgentMode::Build).await;
    let cap_b = rig.agent(rig.leads[1], AgentMode::Build).await;

    let empty = rig.read(&cap_a, "browser.tabs", json!({})).await.unwrap();
    assert!(
        empty["text"].as_str().unwrap().contains("no tabs open"),
        "{empty}"
    );

    let user_tab = rig.tab(None, true).await;
    let tab_a = rig.tab(Some(&cap_a), false).await;
    let tab_b = rig.tab(Some(&cap_b), false).await;

    let listed = rig.read(&cap_a, "browser.tabs", json!({})).await.unwrap();
    let text = listed["text"].as_str().unwrap();
    assert!(text.contains(&format!("tab {} · yours", tab_a.0)), "{text}");
    assert!(
        text.contains(&format!("tab {} · the user's", user_tab.0)),
        "{text}"
    );
    assert!(
        text.contains(&format!("tab {} · session #{}", tab_b.0, rig.leads[1].0)),
        "{text}"
    );

    for foreign in [user_tab, tab_b] {
        let refused = rig
            .act(&cap_a, "browser.tab.close", json!({"tab": foreign.0}))
            .await;
        assert_eq!(code(refused), SurfaceErrorCode::NotAllowed);
    }
    let unknown = rig
        .act(&cap_a, "browser.tab.close", json!({"tab": 999}))
        .await;
    assert_eq!(code(unknown), SurfaceErrorCode::NotFound);
    let still = rig.read(&cap_a, "browser.tabs", json!({})).await.unwrap();
    assert_eq!(still["data"]["total"], 3);

    let closed = rig
        .act(&cap_a, "browser.tab.close", json!({"tab": tab_a.0}))
        .await
        .expect("an agent closes its own tab");
    assert_eq!(
        closed["text"],
        format!("closed your browser tab {}", tab_a.0)
    );
    let after = rig.read(&cap_a, "browser.tabs", json!({})).await.unwrap();
    assert_eq!(after["data"]["total"], 2);
    assert!(
        !after["text"].as_str().unwrap().contains("yours"),
        "{after}"
    );
    rig.finish().await;
}

#[tokio::test]
async fn misc_errors_teach() {
    let rig = Rig::new("errors", 3).await;
    let cap_a = rig.agent(rig.leads[0], AgentMode::Build).await;
    let head = rig.head_for(&cap_a).await;
    let cap_b = rig.agent(rig.leads[1], AgentMode::Build).await;
    let plan = rig.agent(rig.leads[2], AgentMode::Plan).await;
    let user_tab = rig.tab(None, true).await;

    let mut texts: Vec<String> = Vec::new();
    let mut push = |result: Result<Value, SurfaceError>| {
        texts.push(result.expect_err("expected an error").to_text());
    };
    push(rig.act(&plan, "index.refresh", json!({})).await);
    push(rig.read(&cap_b, "head.diff", json!({"head": head.0})).await);
    push(rig.read(&cap_a, "head.diff", json!({})).await);
    push(
        rig.read(&cap_a, "head.diff", json!({"head": head.0, "lead": "x"}))
            .await,
    );
    push(
        rig.act(&cap_a, "browser.tab.close", json!({"tab": user_tab.0}))
            .await,
    );
    push(
        rig.act(&cap_a, "browser.tab.close", json!({"tab": 999}))
            .await,
    );
    push(rig.act(&cap_a, "browser.tab.close", json!({})).await);
    push(rig.read(&cap_a, "browser.tabs", json!({"tabs": 1})).await);
    insta::assert_snapshot!(texts.join("\n---\n"));
    rig.finish().await;
}
