//! Daemon-side wiring for the browser service: per-project service construction from the
//! install map, capability-derived agent callers, ephemeral subscription streams and durable
//! browser facts on the hub.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use forge_browser::NoSignIns;
use forge_browser::install::{install_chrome, install_plan};
use forge_browser::service::{BrowserService, BrowserServiceConfig, Caller};
use forge_core::browser::{
    BrowserAccess, BrowserCall, BrowserError, BrowserInput, BrowserTabView, BrowserView,
    ControlCmd, HttpUrl, TabId, strip_url_query_and_fragment,
};
use forge_core::ipc_browser::{
    BrowserAdmin, BrowserAdminReply, BrowserEvent, TabLifecycle, ViewportHint,
};
use forge_core::{NewEvent, ProjectId, SessionId, Topic};
use forge_paths::DataDir;
use forge_paths::install_map::{InstallMap, InstalledBy};
use forge_store::Store;
use tokio::sync::Mutex as AsyncMutex;

use crate::hub::{EventHub, blocking};
use crate::hydra_wire::McpCaps;

/// Builds one project browser service. Tests inject a factory backed by `FakeCdp`.
pub trait BrowserFactory: std::fmt::Debug + Send + Sync + 'static {
    /// Build the service for one already-populated configuration.
    fn build(&self, config: BrowserServiceConfig) -> BrowserService;
}

/// Production factory. Chrome is still lazy: building the service performs no process or
/// network work.
#[derive(Debug, Default)]
pub struct DefaultBrowserFactory;

impl BrowserFactory for DefaultBrowserFactory {
    fn build(&self, config: BrowserServiceConfig) -> BrowserService {
        BrowserService::new(config, Arc::new(NoSignIns))
    }
}

struct ServicesInner {
    data: DataDir,
    store: Arc<dyn Store>,
    hub: Arc<EventHub>,
    factory: Arc<dyn BrowserFactory>,
    services: AsyncMutex<HashMap<ProjectId, BrowserService>>,
    tabs: Mutex<HashMap<TabId, ProjectId>>,
    published_steps: Mutex<HashMap<ProjectId, u64>>,
    event_order: AsyncMutex<()>,
}

/// One daemon-owned collection of lazy per-project browser services.
#[derive(Clone)]
pub struct BrowserServices {
    inner: Arc<ServicesInner>,
}

impl std::fmt::Debug for BrowserServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserServices").finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn durable_tab_row(row: &BrowserTabView) -> BrowserTabView {
    let mut row = row.clone();
    row.url = strip_url_query_and_fragment(&row.url);
    row
}

impl BrowserServices {
    /// Construct the collection. No Chrome process starts here.
    pub fn new(
        data: DataDir,
        store: Arc<dyn Store>,
        hub: Arc<EventHub>,
        factory: Option<Arc<dyn BrowserFactory>>,
    ) -> Self {
        Self {
            inner: Arc::new(ServicesInner {
                data,
                store,
                hub,
                factory: factory.unwrap_or_else(|| Arc::new(DefaultBrowserFactory)),
                services: AsyncMutex::new(HashMap::new()),
                tabs: Mutex::new(HashMap::new()),
                published_steps: Mutex::new(HashMap::new()),
                event_order: AsyncMutex::new(()),
            }),
        }
    }

    async fn project_root(&self, project: ProjectId) -> Result<PathBuf, BrowserError> {
        let projects = blocking(&self.inner.store, move |store| store.projects())
            .await
            .map_err(|err| BrowserError::Backend(format!("store: {err}")))?;
        projects
            .into_iter()
            .find(|row| row.id == project)
            .map(|row| row.root)
            .ok_or_else(|| BrowserError::Refused("browser project not found".into()))
    }

    fn installed_chrome(&self) -> (Option<PathBuf>, Option<String>) {
        let Ok(map) = InstallMap::open(&self.inner.data) else {
            return (None, None);
        };
        let Some(record) = map
            .list()
            .iter()
            .rev()
            .find(|entry| entry.name == "chrome-for-testing")
        else {
            return (None, None);
        };
        let Some(pin) = forge_browser::pins::current_pin() else {
            return (None, record.version.clone());
        };
        let binary = record.path.join(pin.binary_rel);
        if binary.is_file() {
            (Some(binary), record.version.clone())
        } else {
            (None, record.version.clone())
        }
    }

    /// Get or lazily construct the service for one project. Construction itself is local-only.
    pub async fn service(&self, project: ProjectId) -> Result<BrowserService, BrowserError> {
        if let Some(service) = self.inner.services.lock().await.get(&project).cloned() {
            return Ok(service);
        }
        let root = self.project_root(project).await?;
        let mut services = self.inner.services.lock().await;
        if let Some(service) = services.get(&project) {
            return Ok(service.clone());
        }
        let (chrome_binary, installed_version) = self.installed_chrome();
        let tab_base = (project.0.max(0) as u64).saturating_mul(1_u64 << 32);
        let mut config = BrowserServiceConfig::new(project, root.clone(), chrome_binary)
            .with_data_dir(self.inner.data.root().to_path_buf())
            .with_tab_base(tab_base);
        if let Some(version) = installed_version {
            config = config.with_installed_version(version);
        }
        let service = self.inner.factory.build(config);
        services.insert(project, service.clone());
        Ok(service)
    }

    fn remember_tabs(&self, project: ProjectId, view: &BrowserView) {
        let mut tabs = lock(&self.inner.tabs);
        for row in &view.tabs {
            tabs.insert(row.id, project);
        }
    }

    fn project_for_tab(&self, tab: TabId) -> Result<ProjectId, BrowserError> {
        lock(&self.inner.tabs)
            .get(&tab)
            .copied()
            .ok_or_else(|| BrowserError::Refused("browser tab not found".into()))
    }

    /// Daemon-wide install status used by the CLI.
    pub fn status(&self) -> (Option<String>, Option<PathBuf>) {
        let (binary, version) = self.installed_chrome();
        (version, binary)
    }

    /// Current view, also refreshing the daemon's tab-to-project index.
    pub async fn view(&self, project: ProjectId) -> Result<BrowserView, BrowserError> {
        let service = self.service(project).await?;
        let view = service.view();
        self.remember_tabs(project, &view);
        Ok(view)
    }

    /// Browser administration. Install is explicit and global; feature and tab mutations are
    /// routed to the owning project service.
    pub async fn admin(&self, admin: BrowserAdmin) -> Result<BrowserAdminReply, BrowserError> {
        match admin {
            BrowserAdmin::InstallPlan { dest } => install_plan(dest),
            BrowserAdmin::Install {
                dest,
                version,
                c_confirmed,
                session,
            } => {
                if version != forge_browser::pins::CFT_VERSION {
                    return Err(BrowserError::Refused(format!(
                        "install version {version} does not match pinned {}",
                        forge_browser::pins::CFT_VERSION
                    )));
                }
                let installed_by = match session {
                    Some(session) => InstalledBy::Agent {
                        session: session.0.to_string(),
                    },
                    None => InstalledBy::User,
                };
                let reply =
                    install_chrome(&self.inner.data, dest, c_confirmed, installed_by).await?;
                self.reset_after_install().await;
                Ok(reply)
            }
            BrowserAdmin::SetEnabled { project, enabled } => {
                let service = self.service(project).await?;
                service
                    .admin(BrowserAdmin::SetEnabled { project, enabled })
                    .await
            }
            BrowserAdmin::CloseTab { tab } => {
                self.close_tab(tab).await?;
                Ok(BrowserAdminReply::Ok)
            }
        }
    }

    async fn reset_after_install(&self) {
        let services = {
            let mut guard = self.inner.services.lock().await;
            guard
                .drain()
                .map(|(_, service)| service)
                .collect::<Vec<_>>()
        };
        lock(&self.inner.tabs).clear();
        lock(&self.inner.published_steps).clear();
        for service in services {
            let _ = service.shutdown().await;
        }
    }

    /// Resolve an MCP capability to the caller the service expects. The session and access
    /// never come from tool parameters.
    pub fn caller(
        &self,
        caps: &McpCaps,
        cap: &forge_core::hydra::McpCap,
    ) -> Result<(Caller, SessionId, BrowserAccess), BrowserError> {
        let scope = caps.scope(cap).ok_or_else(|| {
            BrowserError::Refused("unknown or expired browser MCP capability".into())
        })?;
        let access = scope.browser_access();
        if access == BrowserAccess::None {
            return Err(BrowserError::Refused(
                "browser access does not permit this call".into(),
            ));
        }
        let session = caps.index_lead(cap).ok_or_else(|| {
            BrowserError::Refused("unknown or expired browser MCP capability".into())
        })?;
        Ok((Caller::Agent { session, access }, session, access))
    }

    /// One capability-derived agent browser call.
    pub async fn agent_call(
        &self,
        project: ProjectId,
        caller: Caller,
        call: BrowserCall,
    ) -> Result<forge_core::browser::BrowserReply, BrowserError> {
        let service = self.service(project).await?;
        let before = service.view();
        let result = service.call(caller, call).await;
        let after = service.view();
        self.remember_tabs(project, &after);
        self.publish_diff(project, &before, &after).await;
        result
    }

    /// Open a user tab in the project profile.
    pub async fn open_user_tab(
        &self,
        project: ProjectId,
        url: Option<HttpUrl>,
    ) -> Result<TabId, BrowserError> {
        let service = self.service(project).await?;
        let before = service.view();
        let result = service.open_user_tab(project, url).await;
        let after = service.view();
        self.remember_tabs(project, &after);
        self.publish_diff(project, &before, &after).await;
        result
    }

    /// Apply a user control command and publish the durable transition.
    pub async fn control(
        &self,
        tab: TabId,
        cmd: ControlCmd,
    ) -> Result<forge_core::browser::Control, BrowserError> {
        let project = self.project_for_tab(tab)?;
        let service = self.service(project).await?;
        let before = service.view();
        let result = service.control(tab, cmd);
        let after = service.view();
        self.remember_tabs(project, &after);
        self.publish_diff(project, &before, &after).await;
        result
    }

    /// Forward user input while the user owns the tab.
    pub async fn input(&self, tab: TabId, input: BrowserInput) -> Result<(), BrowserError> {
        let project = self.project_for_tab(tab)?;
        let service = self.service(project).await?;
        service.input(tab, input).await
    }

    /// Navigate one user-controlled tab and publish the visible row change.
    pub async fn navigate_user_tab(&self, tab: TabId, url: HttpUrl) -> Result<(), BrowserError> {
        let project = self.project_for_tab(tab)?;
        let service = self.service(project).await?;
        let before = service.view();
        let result = service.navigate_user_tab(tab, url).await;
        let after = service.view();
        self.publish_diff(project, &before, &after).await;
        result
    }

    /// Change one tab's device preset and publish the visible row change.
    pub async fn set_device(
        &self,
        tab: TabId,
        preset: forge_core::browser::DevicePreset,
    ) -> Result<(), BrowserError> {
        let project = self.project_for_tab(tab)?;
        let service = self.service(project).await?;
        let before = service.view();
        let result = service.set_device(tab, preset).await;
        let after = service.view();
        self.publish_diff(project, &before, &after).await;
        result
    }

    /// Queue trusted steer text for a session.
    pub async fn steer(&self, session: SessionId, text: String) -> Result<(), BrowserError> {
        let row = blocking(&self.inner.store, move |store| store.session_row(session))
            .await
            .map_err(|err| BrowserError::Backend(format!("store: {err}")))?;
        let project = row.session.project;
        let service = self.service(project).await?;
        let before = service.view();
        service.steer(session, text);
        let after = service.view();
        self.publish_diff(project, &before, &after).await;
        Ok(())
    }

    /// Close one tab and publish its durable lifecycle event.
    pub async fn close_tab(&self, tab: TabId) -> Result<(), BrowserError> {
        let project = self.project_for_tab(tab)?;
        let service = self.service(project).await?;
        let before = service.view();
        let result = service.close_tab(tab).await;
        let after = service.view();
        self.publish_diff(project, &before, &after).await;
        if result.is_ok() {
            lock(&self.inner.tabs).remove(&tab);
        }
        result
    }

    /// Subscribe to one tab's ephemeral pushes.
    pub async fn subscribe(
        &self,
        tab: TabId,
        hint: ViewportHint,
    ) -> Result<forge_browser::BrowserSub, BrowserError> {
        let project = self.project_for_tab(tab)?;
        let service = self.service(project).await?;
        service.subscribe(tab, hint).await
    }

    /// Stop every project browser. Agent turns are independent and are not interrupted.
    pub async fn shutdown(&self) {
        let services = {
            let mut guard = self.inner.services.lock().await;
            guard
                .drain()
                .map(|(_, service)| service)
                .collect::<Vec<_>>()
        };
        for service in services {
            if let Err(err) = service.shutdown().await {
                tracing::warn!(%err, "browser service shutdown failed");
            }
        }
    }

    async fn publish_diff(&self, project: ProjectId, before: &BrowserView, after: &BrowserView) {
        let _ordered = self.inner.event_order.lock().await;
        let before_rows = before
            .tabs
            .iter()
            .map(|row| (row.id, row))
            .collect::<HashMap<_, _>>();
        let after_rows = after
            .tabs
            .iter()
            .map(|row| (row.id, row))
            .collect::<HashMap<_, _>>();
        for row in &after.tabs {
            let lifecycle = match before_rows.get(&row.id) {
                None => Some(TabLifecycle::Opened),
                Some(old) if *old != row => Some(TabLifecycle::Changed),
                _ => None,
            };
            if let Some(lifecycle) = lifecycle {
                self.publish(
                    project,
                    "browser.tab",
                    BrowserEvent::Tab {
                        tab: row.id,
                        lifecycle,
                        row: durable_tab_row(row),
                    },
                )
                .await;
            }
            if before_rows
                .get(&row.id)
                .is_some_and(|old| old.control != row.control)
            {
                self.publish(
                    project,
                    "browser.control",
                    BrowserEvent::Control {
                        tab: row.id,
                        control: row.control,
                    },
                )
                .await;
            }
        }
        for row in &before.tabs {
            if !after_rows.contains_key(&row.id) {
                self.publish(
                    project,
                    "browser.tab",
                    BrowserEvent::Tab {
                        tab: row.id,
                        lifecycle: TabLifecycle::Closed,
                        row: durable_tab_row(row),
                    },
                )
                .await;
            }
        }
        let published = lock(&self.inner.published_steps)
            .get(&project)
            .copied()
            .unwrap_or(0);
        let mut high_water = published;
        for step in after
            .steps
            .iter()
            .filter(|step| step.seq > published)
            .cloned()
        {
            self.publish(
                project,
                "browser.step",
                BrowserEvent::Step { step: step.clone() },
            )
            .await;
            high_water = high_water.max(step.seq);
        }
        if high_water != published {
            lock(&self.inner.published_steps).insert(project, high_water);
        }
    }

    async fn publish(&self, project: ProjectId, kind: &str, event: BrowserEvent) {
        let payload = serde_json::to_value(event)
            .unwrap_or_else(|_| serde_json::json!({"browser_event":"serialization_failed"}));
        let new = NewEvent {
            topic: Topic::project(project),
            kind: kind.to_owned(),
            payload,
        };
        if let Err(err) = self.inner.hub.publish(new).await {
            tracing::warn!(%err, %kind, "browser event could not be published");
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::*;
    use forge_browser::{FakeCdp, NoSignIns};
    use forge_core::browser::{BrowserAccess, BrowserCall, HttpUrl};
    use forge_store::SqliteStore;
    use serde_json::json;

    struct FakeFactory {
        fake: Arc<FakeCdp>,
    }

    impl std::fmt::Debug for FakeFactory {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("FakeFactory").finish_non_exhaustive()
        }
    }

    impl BrowserFactory for FakeFactory {
        fn build(&self, config: BrowserServiceConfig) -> BrowserService {
            BrowserService::with_cdp(config, self.fake.clone(), Arc::new(NoSignIns))
        }
    }

    fn queue_agent_tab(fake: &FakeCdp) {
        fake.respond_for(
            "Target.createBrowserContext",
            json!({"browserContextId":"ctx-test"}),
        );
        fake.respond_for("Target.createTarget", json!({"targetId":"target-test"}));
        fake.respond_for("Target.attachToTarget", json!({"sessionId":"cdp-test"}));
    }

    fn harness() -> (
        tempfile::TempDir,
        Arc<FakeCdp>,
        BrowserServices,
        ProjectId,
        Arc<dyn Store>,
    ) {
        let temp = tempfile::tempdir().expect("temp");
        let data = DataDir::from_flag(&temp.path().join("data")).expect("data dir");
        let store: Arc<dyn Store> = Arc::new(SqliteStore::open(&data.db_path()).expect("store"));
        let project_root = temp.path().join("project");
        std::fs::create_dir_all(&project_root).expect("project root");
        let project = store
            .upsert_project(&project_root, "browser-wire-test")
            .expect("project");
        let fake = Arc::new(FakeCdp::new());
        let hub = Arc::new(EventHub::new(store.clone(), 16));
        let services = BrowserServices::new(
            data,
            store.clone(),
            hub,
            Some(Arc::new(FakeFactory { fake: fake.clone() })),
        );
        (temp, fake, services, project.id, store)
    }

    async fn navigate(services: &BrowserServices, project: ProjectId, url: &str) {
        services
            .agent_call(
                project,
                Caller::Agent {
                    session: SessionId(7),
                    access: BrowserAccess::Full,
                },
                BrowserCall::Navigate {
                    url: HttpUrl::new(url).expect("url"),
                },
            )
            .await
            .expect("navigate");
    }

    #[tokio::test]
    async fn steps_publish_after_reinstall() {
        let (_temp, fake, services, project, store) = harness();
        queue_agent_tab(&fake);
        queue_agent_tab(&fake);
        navigate(&services, project, "https://example.com/one").await;
        services.reset_after_install().await;
        navigate(&services, project, "https://example.com/two").await;

        let events = store
            .events_after(None, Some(&Topic::project(project)), 100)
            .expect("events");
        let steps = events
            .iter()
            .filter(|event| event.kind == "browser.step")
            .count();
        assert_eq!(steps, 2, "events: {events:?}");
    }

    fn queue_user_tab(fake: &FakeCdp) {
        fake.respond_for(
            "Target.createTarget",
            json!({"targetId":"user-target-test"}),
        );
        fake.respond_for(
            "Target.attachToTarget",
            json!({"sessionId":"cdp-user-test"}),
        );
    }

    #[tokio::test]
    async fn durable_user_step_strips_url_query() {
        let (_temp, fake, services, project, store) = harness();
        queue_user_tab(&fake);
        let tab = services
            .open_user_tab(project, None)
            .await
            .expect("open user tab");
        services
            .navigate_user_tab(
                tab,
                HttpUrl::new(
                    "https://example.com/callback?code=oauth-secret#token=fragment-secret",
                )
                .expect("url"),
            )
            .await
            .expect("user navigate");

        let events = store
            .events_after(None, Some(&Topic::project(project)), 100)
            .expect("events");
        let step = events
            .iter()
            .find(|event| event.kind == "browser.step")
            .expect("step event");
        let what = step.payload["step"]["what"].as_str().expect("step what");
        assert!(!what.contains("oauth-secret"), "{what}");
        assert!(!what.contains("fragment-secret"), "{what}");
    }

    #[tokio::test]
    async fn durable_tab_event_strips_url_query() {
        let (_temp, fake, services, project, store) = harness();
        queue_agent_tab(&fake);
        navigate(
            &services,
            project,
            "https://example.com/callback?code=oauth-secret#token=fragment-secret",
        )
        .await;

        let events = store
            .events_after(None, Some(&Topic::project(project)), 100)
            .expect("events");
        let tab = events
            .iter()
            .find(|event| event.kind == "browser.tab")
            .expect("tab event");
        assert_eq!(
            tab.payload["row"]["url"],
            serde_json::Value::String("https://example.com/callback".into()),
            "durable tab row must not retain query or fragment secrets"
        );
        let step = events
            .iter()
            .find(|event| event.kind == "browser.step")
            .expect("step event");
        let what = step.payload["step"]["what"].as_str().expect("step what");
        assert!(!what.contains("oauth-secret"), "{what}");
        assert!(!what.contains("fragment-secret"), "{what}");
    }
}
