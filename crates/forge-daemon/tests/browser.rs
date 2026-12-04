#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{config, data_dir, scratch_base, start};
use forge_browser::cdp::{CdpEvent, CdpSession};
use forge_browser::service::{BrowserService, BrowserServiceConfig, Caller};
use forge_browser::{FakeCdp, FakeViews, NoSignIns};
use forge_core::browser::{BrowserAccess, BrowserCall, BrowserPush, DevicePreset, HttpUrl};
use forge_core::hydra::McpScope;
use forge_core::ipc_browser::{BrowserRequest, BrowserServiceReply, HistoryStep, ViewportHint};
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
        BrowserService::with_cdp(
            config.with_view_host(FakeViews::new(self.fake.clone())),
            self.fake.clone(),
            Arc::new(NoSignIns),
        )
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
    drop(data);
    let services = BrowserServices::new(store, hub, None);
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
    let reloaded = client
        .browser(
            None,
            BrowserRequest::History {
                tab,
                step: HistoryStep::Reload,
            },
        )
        .await
        .expect("history reply");
    assert!(matches!(reloaded.result, Ok(BrowserServiceReply::Ok)));
    assert_eq!(
        fake.calls()
            .iter()
            .filter(|call| call.method == "Page.reload")
            .count(),
        1
    );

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
    let hub = Arc::new(EventHub::new(store.clone(), 16));
    let services = BrowserServices::new(store.clone(), hub, Some(Arc::new(Factory { fake })));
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
    let hub = Arc::new(EventHub::new(store.clone(), 16));
    let services = BrowserServices::new(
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
        session: Some(FakeViews::session(tab)),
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

struct ViewsFactory {
    fake: Arc<FakeCdp>,
}

impl std::fmt::Debug for ViewsFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewsFactory").finish_non_exhaustive()
    }
}

impl BrowserFactory for ViewsFactory {
    fn build(&self, config: BrowserServiceConfig) -> BrowserService {
        BrowserService::with_cdp(config, self.fake.clone(), Arc::new(NoSignIns))
    }
}

fn answer_view(fake: &FakeCdp, push: &BrowserPush, target: &str, session: &str) {
    let BrowserPush::OpenView { url, .. } = push else {
        panic!("expected OpenView, got {push:?}");
    };
    fake.respond_for(
        "Target.getTargets",
        json!({"targetInfos": [{"targetId": target, "type": "page", "url": url}]}),
    );
    fake.respond_for("Target.attachToTarget", json!({"sessionId": session}));
}

fn views_harness(name: &str) -> (Arc<FakeCdp>, BrowserServices, ProjectId, std::path::PathBuf) {
    let data = data_dir(name);
    let store: Arc<dyn Store> = Arc::new(SqliteStore::open(&data.db_path()).expect("store"));
    let project_root = root(name);
    let project = store.upsert_project(&project_root, name).expect("project");
    let fake = Arc::new(FakeCdp::new());
    let hub = Arc::new(EventHub::new(store.clone(), 16));
    let services = BrowserServices::new(
        store,
        hub,
        Some(Arc::new(ViewsFactory { fake: fake.clone() })),
    );
    (fake, services, project.id, project_root)
}

#[tokio::test]
async fn agent_tab_opens_a_window_view_in_its_own_profile_and_attaches_to_it() {
    let (fake, services, project, project_root) = views_harness("agent-view");
    let mut window = services.host_views();
    let window_fake = fake.clone();
    let opened = tokio::spawn(async move {
        let push = window.recv().await.expect("OpenView push");
        answer_view(&window_fake, &push, "view-target", "view-session");
        (push, window)
    });

    navigate(&services, project, BrowserAccess::Full).await;

    let (push, _window) = opened.await.expect("window task");
    let BrowserPush::OpenView {
        tab,
        owner,
        profile,
        url,
    } = push
    else {
        panic!("expected OpenView");
    };
    assert_eq!(
        owner,
        forge_core::browser::TabOwner::Agent {
            session: SessionId(7)
        }
    );
    assert_eq!(
        profile,
        project_root
            .join(".forge")
            .join("browser")
            .join("agents")
            .join("7")
    );
    assert_eq!(url, format!("about:blank#forge-tab-{}", tab.0));
    let calls = fake.calls();
    assert!(
        !calls.iter().any(|call| matches!(
            call.method,
            "Target.createTarget" | "Target.createBrowserContext"
        )),
        "tabs come from the window, not from CDP: {calls:?}"
    );
    let attach = calls
        .iter()
        .find(|call| call.method == "Target.attachToTarget")
        .expect("attach");
    assert_eq!(attach.params["targetId"], "view-target");
    let navigation = calls
        .iter()
        .find(|call| call.method == "Page.navigate")
        .expect("navigate");
    assert_eq!(navigation.session, Some(CdpSession("view-session".into())));
    assert_eq!(navigation.params["url"], "https://example.com/");
    let view = services.view(project).await.expect("view");
    assert_eq!(view.tabs.len(), 1);
    assert_eq!(view.tabs[0].id, tab);
}

#[tokio::test]
async fn agent_and_user_close_the_agents_tab_through_close_view_only() {
    let (fake, services, project, _root) = views_harness("agent-close");
    let mut window = services.host_views();
    let (pushes_tx, mut pushes) = tokio::sync::mpsc::unbounded_channel();
    let window_fake = fake.clone();
    tokio::spawn(async move {
        let mut views = 0;
        while let Some(push) = window.recv().await {
            if matches!(push, BrowserPush::OpenView { .. }) {
                views += 1;
                let target = format!("view-{views}");
                answer_view(&window_fake, &push, &target, &target);
            }
            if pushes_tx.send(push).is_err() {
                break;
            }
        }
    });
    let mut next_push = async move || {
        tokio::time::timeout(Duration::from_secs(5), pushes.recv())
            .await
            .expect("a window push")
            .expect("window open")
    };

    navigate(&services, project, BrowserAccess::ReadOnly).await;
    let BrowserPush::OpenView { tab, .. } = next_push().await else {
        panic!("expected OpenView");
    };
    let reply = services
        .agent_call(project, caller(BrowserAccess::ReadOnly), BrowserCall::Close)
        .await
        .expect("browser_close");
    assert!(matches!(
        reply,
        forge_core::browser::BrowserReply::Text { .. }
    ));
    assert_eq!(next_push().await, BrowserPush::CloseView { tab });
    assert!(services.view(project).await.expect("view").tabs.is_empty());
    services
        .agent_call(project, caller(BrowserAccess::ReadOnly), BrowserCall::Close)
        .await
        .expect("closing twice is quiet");

    navigate(&services, project, BrowserAccess::Full).await;
    let BrowserPush::OpenView { tab, .. } = next_push().await else {
        panic!("expected OpenView");
    };
    services
        .control(tab, forge_core::browser::ControlCmd::Stop)
        .await
        .expect("stop");
    services.close_tab(tab).await.expect("the user closes it");
    assert_eq!(next_push().await, BrowserPush::CloseView { tab });
    assert!(
        !fake
            .calls()
            .iter()
            .any(|call| matches!(call.method, "Target.closeTarget" | "Browser.close")),
        "WebView2 tabs close through CloseView only (D153)"
    );
}

#[tokio::test]
async fn a_turn_end_closes_the_agents_tab_through_close_view() {
    let data = data_dir("turn-end-close");
    let store: Arc<dyn Store> = Arc::new(SqliteStore::open(&data.db_path()).expect("store"));
    let project_root = root("turn-end-close");
    let project = store
        .upsert_project(&project_root, "turn-end-close")
        .expect("project")
        .id;
    let session = store.create_session(project, "agent").expect("session").id;
    let fake = Arc::new(FakeCdp::new());
    let hub = Arc::new(EventHub::new(store.clone(), 16));
    let services = BrowserServices::new(
        store,
        hub,
        Some(Arc::new(ViewsFactory { fake: fake.clone() })),
    );
    let (endings, rx) = tokio::sync::broadcast::channel(4);
    services.close_tabs_after_turns(rx);
    let mut window = services.host_views();
    let window_fake = fake.clone();
    let opened = tokio::spawn(async move {
        let push = window.recv().await.expect("OpenView push");
        answer_view(&window_fake, &push, "turn-view", "turn-view");
        let BrowserPush::OpenView { tab, .. } = push else {
            panic!("expected OpenView");
        };
        (tab, window)
    });
    services
        .agent_call(
            project,
            Caller::Agent {
                session,
                access: BrowserAccess::Full,
            },
            BrowserCall::Navigate {
                url: url("https://example.com/"),
            },
        )
        .await
        .expect("navigate");
    let (tab, mut window) = opened.await.expect("window task");

    endings.send(session).expect("turn ended");
    let closed = tokio::time::timeout(Duration::from_secs(5), window.recv())
        .await
        .expect("the turn end closes the view");
    assert_eq!(closed, Some(BrowserPush::CloseView { tab }));
    assert!(services.view(project).await.expect("view").tabs.is_empty());
}

#[tokio::test]
async fn browser_tools_without_a_window_say_open_forge() {
    let (fake, services, project, _root) = views_harness("no-window");
    let call = || {
        services.agent_call(
            project,
            caller(BrowserAccess::Full),
            BrowserCall::Navigate {
                url: url("https://example.com/"),
            },
        )
    };
    let error = call().await.expect_err("no window");
    assert_eq!(error, forge_core::browser::BrowserError::NoWindow);
    assert_eq!(error.to_string(), "Open Forge to use the browser");

    let window = services.host_views();
    drop(window);
    assert_eq!(
        call().await.expect_err("window closed"),
        forge_core::browser::BrowserError::NoWindow
    );
    assert!(fake.calls().is_empty(), "no CDP traffic without a window");
}

#[tokio::test]
async fn the_window_connection_hosts_views_and_reports_failures() {
    let data = data_dir("view-host-ipc");
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("store"));
    let project_root = root("view-host-ipc");
    let project = store
        .upsert_project(&project_root, "view-host-ipc")
        .expect("project");
    let fake = Arc::new(FakeCdp::new());
    let mut daemon_config = config(&data);
    daemon_config.browser_factory = Some(Arc::new(ViewsFactory { fake: fake.clone() }));
    let daemon = start(daemon_config, store.clone()).await;
    let mut window = Client::connect(&data, "forge-ui-browser-views")
        .await
        .expect("window client");
    let hosted = window
        .browser(None, BrowserRequest::HostViews)
        .await
        .expect("host views");
    let Ok(BrowserServiceReply::Subscribed { sub }) = hosted.result else {
        panic!("unexpected host reply: {hosted:?}");
    };
    let ui = Arc::new(
        Client::connect(&data, "forge-ui-browser")
            .await
            .expect("ui client"),
    );
    let open = |ui: Arc<Client>| {
        tokio::spawn(async move {
            ui.browser(
                None,
                BrowserRequest::OpenUserTab {
                    project: project.id,
                    url: None,
                },
            )
            .await
            .expect("open reply")
        })
    };

    let opening = open(ui.clone());
    let (from, tab, push) = window.next_browser_event().await.expect("OpenView");
    assert_eq!(from, sub);
    let BrowserPush::OpenView { owner, profile, .. } = &push else {
        panic!("expected OpenView, got {push:?}");
    };
    assert_eq!(*owner, forge_core::browser::TabOwner::User);
    assert_eq!(
        *profile,
        project_root.join(".forge").join("browser").join("profile")
    );
    answer_view(&fake, &push, "user-view-target", "user-view-session");
    let opened = opening.await.expect("open task");
    assert!(
        matches!(opened.result, Ok(BrowserServiceReply::Tab { tab: got }) if got == tab),
        "{opened:?}"
    );

    fake.respond_for("Page.captureScreenshot", json!({"data": "aGVsbG8="}));
    let still = ui
        .browser(None, BrowserRequest::Still { tab })
        .await
        .expect("still");
    match still.result {
        Ok(BrowserServiceReply::Still { jpeg }) => assert_eq!(jpeg.as_slice(), b"hello"),
        other => panic!("unexpected still reply: {other:?}"),
    }

    let closed = ui
        .browser(
            None,
            BrowserRequest::Admin(forge_core::ipc_browser::BrowserAdmin::CloseTab { tab }),
        )
        .await
        .expect("close");
    assert!(closed.result.is_ok(), "{closed:?}");
    let (_, closed_tab, push) = window.next_browser_event().await.expect("CloseView");
    assert_eq!((closed_tab, push), (tab, BrowserPush::CloseView { tab }));
    assert!(
        !fake
            .calls()
            .iter()
            .any(|call| call.method == "Target.closeTarget"),
        "the window closes its own view"
    );

    let opening = open(ui.clone());
    let (_, failed_tab, push) = window.next_browser_event().await.expect("second OpenView");
    assert!(matches!(push, BrowserPush::OpenView { .. }));
    let reported = window
        .browser(
            None,
            BrowserRequest::ViewFailed {
                tab: failed_tab,
                message: "WebView2 is missing".into(),
            },
        )
        .await
        .expect("report");
    assert!(reported.result.is_ok());
    let failed = opening.await.expect("open task");
    assert_eq!(
        failed.result,
        Err(forge_core::browser::BrowserError::Backend(
            "WebView2 is missing".into()
        ))
    );
    let (_, _, push) = window
        .next_browser_event()
        .await
        .expect("cleanup CloseView");
    assert_eq!(push, BrowserPush::CloseView { tab: failed_tab });
    drop(window);
    drop(ui);
    daemon.stop().await.expect("stop daemon");
}

#[tokio::test]
async fn a_deleted_session_takes_its_browser_profile_with_it() {
    let data = data_dir("end-session");
    let store: Arc<dyn Store> = Arc::new(SqliteStore::open(&data.db_path()).expect("store"));
    let project_root = root("end-session");
    let project = store
        .upsert_project(&project_root, "end-session")
        .expect("project");
    let fake = Arc::new(FakeCdp::new());
    let hub = Arc::new(EventHub::new(store.clone(), 16));
    let services = BrowserServices::new(store, hub, Some(Arc::new(Factory { fake })));
    navigate(&services, project.id, BrowserAccess::Full).await;
    let agents = project_root.join(".forge").join("browser").join("agents");
    std::fs::create_dir_all(agents.join("7").join("EBWebView")).unwrap();
    std::fs::create_dir_all(agents.join("8")).unwrap();

    services.end_session(project.id, SessionId(7)).await;

    assert!(services.view(project.id).await.unwrap().tabs.is_empty());
    assert!(!agents.join("7").exists());
    assert!(agents.join("8").exists());
}
