#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{config, data_dir, scratch_base, start};
use forge_browser::cdp::{CdpEvent, CdpSession};
use forge_browser::service::{BrowserService, BrowserServiceConfig, Caller};
use forge_browser::{FakeCdp, NoSignIns};
use forge_core::browser::{BrowserAccess, BrowserCall, BrowserPush, DevicePreset, HttpUrl};
use forge_core::hydra::McpScope;
use forge_core::ipc_browser::{BrowserRequest, BrowserServiceReply, ViewportHint};
use forge_core::{ProjectId, SessionId, Topic};
use forge_daemon::browser_wire::{BrowserFactory, BrowserServices};
use forge_daemon::client::Client;
use forge_daemon::hub::EventHub;
use forge_daemon::hydra_wire::McpCaps;
use forge_store::{SqliteStore, Store};
use serde_json::json;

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

fn root(name: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let root = scratch_base().join(format!(
        "daemon-browser-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn queue_agent_tab(fake: &FakeCdp) {
    fake.respond_for(
        "Target.createBrowserContext",
        json!({"browserContextId":"ctx-daemon"}),
    );
    fake.respond_for("Target.createTarget", json!({"targetId":"target-daemon"}));
    fake.respond_for("Target.attachToTarget", json!({"sessionId":"cdp-daemon"}));
}

fn queue_user_tab(fake: &FakeCdp) {
    fake.respond_for(
        "Target.createTarget",
        json!({"targetId":"user-target-daemon"}),
    );
    fake.respond_for(
        "Target.attachToTarget",
        json!({"sessionId":"cdp-user-daemon"}),
    );
}

fn caller(access: BrowserAccess) -> Caller {
    Caller::Agent {
        session: SessionId(7),
        access,
    }
}

fn url(text: &str) -> HttpUrl {
    HttpUrl::new(text).expect("url")
}

async fn navigate(services: &BrowserServices, project: ProjectId, access: BrowserAccess) {
    services
        .agent_call(
            project,
            caller(access),
            BrowserCall::Navigate {
                url: url("https://example.com/"),
            },
        )
        .await
        .expect("navigate");
}

#[tokio::test]
async fn agent_session_comes_from_cap_not_params() {
    let data = data_dir("cap-caller");
    let store: Arc<dyn Store> = Arc::new(SqliteStore::open(&data.db_path()).expect("store"));
    let hub = Arc::new(EventHub::new(store.clone(), 16));
    let services = BrowserServices::new(data.clone(), store, hub, None);
    let caps = McpCaps::default();
    let cap = caps.mint(
        SessionId(42),
        McpScope::index_only().with_browser(BrowserAccess::ReadOnly),
    );
    let (caller, session, access) = services.caller(&caps, &cap).expect("resolve cap");
    assert_eq!(session, SessionId(42));
    assert_eq!(access, BrowserAccess::ReadOnly);
    assert_eq!(
        caller,
        Caller::Agent {
            session: SessionId(42),
            access: BrowserAccess::ReadOnly,
        }
    );
}

#[tokio::test]
async fn user_navigate_and_device_requests_cross_ipc() {
    let data = data_dir("user-navigate-ipc");
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("store"));
    let project_root = root("user-navigate-ipc");
    let project = store
        .upsert_project(&project_root, "user-navigate-ipc")
        .expect("project");
    let fake = Arc::new(FakeCdp::new());
    queue_user_tab(&fake);
    let mut daemon_config = config(&data);
    daemon_config.browser_factory = Some(Arc::new(Factory { fake: fake.clone() }));
    let daemon = start(daemon_config, store.clone()).await;
    let client = Client::connect(&data, "browser-user-actions")
        .await
        .expect("client");

    let opened = client
        .browser(
            None,
            BrowserRequest::OpenUserTab {
                project: project.id,
                url: None,
            },
        )
        .await
        .expect("open reply");
    let tab = match opened.result {
        Ok(BrowserServiceReply::Tab { tab }) => tab,
        other => panic!("unexpected open reply: {other:?}"),
    };
    let destination = url("https://example.com/user-next");
    let navigated = client
        .browser(
            None,
            BrowserRequest::Navigate {
                tab,
                url: destination.clone(),
            },
        )
        .await
        .expect("navigate reply");
    assert!(matches!(navigated.result, Ok(BrowserServiceReply::Ok)));
    let device = client
        .browser(
            None,
            BrowserRequest::SetDevice {
                tab,
                preset: DevicePreset::Tablet,
            },
        )
        .await
        .expect("device reply");
    assert!(matches!(device.result, Ok(BrowserServiceReply::Ok)));

    let navigations = fake
        .calls()
        .into_iter()
        .filter(|call| call.method == "Page.navigate")
        .collect::<Vec<_>>();
    assert_eq!(
        navigations.last().expect("navigation").params["url"],
        destination.as_str()
    );
    let metrics = fake
        .calls()
        .into_iter()
        .filter(|call| call.method == "Emulation.setDeviceMetricsOverride")
        .collect::<Vec<_>>();
    assert_eq!(metrics.last().expect("metrics").params["width"], 820);
    drop(client);
    daemon.stop().await.expect("stop daemon");
}

#[tokio::test]
async fn browser_steps_replay_to_late_client() {
    let data = data_dir("step-replay");
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("store"));
    let project_root = root("step-replay");
    let project = store
        .upsert_project(&project_root, "step-replay")
        .expect("project");
    let fake = Arc::new(FakeCdp::new());
    queue_agent_tab(&fake);
    let hub = Arc::new(EventHub::new(store.clone(), 16));
    let services = BrowserServices::new(
        data.clone(),
        store.clone(),
        hub,
        Some(Arc::new(Factory { fake })),
    );
    navigate(&services, project.id, BrowserAccess::Full).await;

    let daemon = start(config(&data), store.clone()).await;
    let mut client = Client::connect(&data, "late-browser-client")
        .await
        .expect("late client");
    client
        .subscribe(None, Some(Topic::project(project.id)))
        .await
        .expect("subscribe project");
    let mut kinds = Vec::new();
    for _ in 0..2 {
        kinds.push(client.next_event().await.expect("event").1.kind);
    }
    assert!(kinds.iter().any(|kind| kind == "browser.step"), "{kinds:?}");
    assert!(kinds.iter().any(|kind| kind == "browser.tab"), "{kinds:?}");
    drop(client);
    daemon.stop().await.expect("stop daemon");
}

#[tokio::test]
async fn frames_never_reach_the_hub_store() {
    let data = data_dir("frames-store");
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("store"));
    let project_root = root("frames-store");
    let project = store
        .upsert_project(&project_root, "frames-store")
        .expect("project");
    let fake = Arc::new(FakeCdp::live());
    queue_agent_tab(&fake);
    let hub = Arc::new(EventHub::new(store.clone(), 16));
    let services = BrowserServices::new(
        data.clone(),
        store.clone(),
        hub,
        Some(Arc::new(Factory { fake: fake.clone() })),
    );
    navigate(&services, project.id, BrowserAccess::Full).await;
    let tab = services.view(project.id).await.expect("view").tabs[0].id;
    let sub = services
        .subscribe(
            tab,
            ViewportHint {
                width: 800,
                height: 600,
            },
        )
        .await
        .expect("subscribe");
    fake.push_event(CdpEvent {
        session: Some(CdpSession("cdp-daemon".into())),
        method: "Page.screencastFrame".into(),
        params: json!({"data":"aGVsbG8=","sessionId":1,"metadata":{"deviceWidth":800,"deviceHeight":600}}),
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if matches!(
            sub.frames.borrow().as_ref(),
            Some(BrowserPush::Frame { .. })
        ) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "frame never reached subscription"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let events = store
        .events_after(None, Some(&Topic::project(project.id)), 100)
        .expect("stored events");
    assert!(
        events.iter().any(|event| event.kind == "browser.step"),
        "durable step missing: {events:?}"
    );
    assert!(
        !events.iter().any(|event| event.kind.contains("frame")),
        "ephemeral frame reached the store: {events:?}"
    );
}

/// A refused browser request must come back as an error and leave the connection usable.
/// (D132). A dead writer would lose every later reply, such as the `+` tab.
#[tokio::test]
async fn browser_error_reply_arrives_and_the_connection_survives() {
    let data = data_dir("error-survives");
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("store"));
    let project_root = root("error-survives");
    let project = store
        .upsert_project(&project_root, "error-survives")
        .expect("project");
    let fake = Arc::new(FakeCdp::new());
    let mut daemon_config = config(&data);
    daemon_config.browser_factory = Some(Arc::new(Factory { fake }));
    let _daemon = start(daemon_config, store.clone()).await;
    let client = Client::connect(&data, "browser-error")
        .await
        .expect("client");

    let refused = client
        .browser(
            None,
            BrowserRequest::Navigate {
                tab: forge_core::browser::TabId(999),
                url: url("https://example.com/"),
            },
        )
        .await
        .expect("error reply arrives");
    assert!(
        matches!(
            refused.result,
            Err(forge_core::browser::BrowserError::Refused(_))
        ),
        "{refused:?}"
    );
    let view = client
        .browser(
            None,
            BrowserRequest::View {
                project: project.id,
            },
        )
        .await
        .expect("the same connection still answers");
    assert!(matches!(view.result, Ok(BrowserServiceReply::View { .. })));
}
