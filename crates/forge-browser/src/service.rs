//! Browser service: the only Forge CDP client. It owns the lazy per-project Chrome host,
//! per-session agent tabs, control state, redaction, steps, steering, input and subscriptions.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use forge_core::browser::{
    Assertion, BrowserAccess, BrowserCall, BrowserError, BrowserInput, BrowserPhase, BrowserPush,
    BrowserReply, BrowserTabView, BrowserView, Control, ControlCmd, DevicePreset, HttpUrl, Ref,
    StepOutcome, TabId, TabOwner, describe,
};
use forge_core::ipc_browser::{BrowserAdmin, BrowserAdminReply, ViewportHint};
use forge_core::{ProjectId, SessionId, now_ms};
use forge_paths::DataDir;
use forge_paths::install_map::InstalledBy;
use forge_paths::os::ContainedChild;
use futures_util::StreamExt;
use serde_json::json;
use tokio::sync::{mpsc, watch};

use crate::cdp::{CdpEvent, CdpLink, CdpSession};
use crate::host::Host;
use crate::install::{install_chrome, install_plan};
use crate::pins::CFT_VERSION;
use crate::policy;
use crate::redact::SecretTap;
use crate::signin::SignIns;
use crate::steps::StepLog;
use crate::tab::{Subscriber, TabHandle, frame_push, lock};

const PAUSED_BUDGET: Duration = Duration::from_secs(45);
const SETTLE_QUIET: Duration = Duration::from_millis(500);
const IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const VIEW_STEPS: usize = 200;
const SUB_EVENTS_CAP: usize = 256;

/// Who invokes a browser action. The daemon mints this from the turn capability; agent calls
/// never carry a tab id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// One agent session and its access level.
    Agent {
        /// Owning session.
        session: SessionId,
        /// Access granted to this turn.
        access: BrowserAccess,
    },
}

/// Service configuration. Test constructors can shorten the time budgets; production defaults
/// match the milestone plan.
#[derive(Debug, Clone)]
pub struct BrowserServiceConfig {
    /// Project this service serves.
    pub project: ProjectId,
    /// Project root.
    pub project_root: PathBuf,
    /// Chrome for Testing binary. `None` means not installed.
    pub chrome_binary: Option<PathBuf>,
    /// Forge data dir used only for install-map writes during explicit installs.
    pub data_dir: Option<PathBuf>,
    /// Installed browser version shown in the view when known.
    pub installed_version: Option<String>,
    /// How long an agent call waits while paused or user-controlled.
    pub pause_budget: Duration,
    /// Quiet period after mutating actions.
    pub settle_quiet: Duration,
    /// How long an empty host stays alive.
    pub idle_timeout: Duration,
    /// First tab id minus one. The daemon uses project-spaced bases so tab ids are unique
    /// across per-project services; direct service tests keep the zero default.
    pub tab_base: u64,
}

impl BrowserServiceConfig {
    /// Production-shaped configuration with plan budgets.
    pub fn new(
        project: ProjectId,
        project_root: impl Into<PathBuf>,
        chrome_binary: Option<PathBuf>,
    ) -> Self {
        BrowserServiceConfig {
            project,
            project_root: project_root.into(),
            chrome_binary,
            data_dir: None,
            installed_version: None,
            pause_budget: PAUSED_BUDGET,
            settle_quiet: SETTLE_QUIET,
            idle_timeout: IDLE_TIMEOUT,
            tab_base: 0,
        }
    }

    /// Set the Forge data dir for explicit installs.
    pub fn with_data_dir(mut self, data_dir: impl Into<PathBuf>) -> Self {
        self.data_dir = Some(data_dir.into());
        self
    }

    /// Set the displayed installed version.
    pub fn with_installed_version(mut self, version: impl Into<String>) -> Self {
        self.installed_version = Some(version.into());
        self
    }

    /// Override the pause budget, mainly for tests.
    pub fn with_pause_budget(mut self, budget: Duration) -> Self {
        self.pause_budget = budget;
        self
    }

    /// Override the settle quiet period, mainly for tests.
    pub fn with_settle_quiet(mut self, quiet: Duration) -> Self {
        self.settle_quiet = quiet;
        self
    }

    /// Override idle shutdown, mainly for tests.
    pub fn with_idle_timeout(mut self, timeout: Duration) -> Self {
        self.idle_timeout = timeout;
        self
    }

    /// Set the tab id base. Production wiring uses this to keep ids globally unique.
    pub fn with_tab_base(mut self, base: u64) -> Self {
        self.tab_base = base;
        self
    }
}

struct ServiceState {
    host: Option<Host>,
    injected_cdp: Option<Arc<dyn CdpLink>>,
    injected_child: Option<ContainedChild>,
    host_crashed: Option<String>,
    restart_notice: Option<String>,
    restart_used: bool,
    tabs: HashMap<TabId, Arc<TabHandle>>,
    next_tab: u64,
    next_subscriber: u64,
    steps: StepLog,
    pending_steer: HashMap<SessionId, Vec<String>>,
    enabled: bool,
    shutdown: bool,
    empty_since: Option<Instant>,
}

impl ServiceState {
    fn new(
        injected_cdp: Option<Arc<dyn CdpLink>>,
        injected_child: Option<ContainedChild>,
        tab_base: u64,
    ) -> Self {
        ServiceState {
            host: None,
            injected_cdp,
            injected_child,
            host_crashed: None,
            restart_notice: None,
            restart_used: false,
            tabs: HashMap::new(),
            next_tab: tab_base.saturating_add(1),
            next_subscriber: 1,
            steps: StepLog::default(),
            pending_steer: HashMap::new(),
            enabled: true,
            shutdown: false,
            empty_since: None,
        }
    }
}

pub(crate) struct ServiceInner {
    config: BrowserServiceConfig,
    signins: Arc<dyn SignIns>,
    state: Mutex<ServiceState>,
    host_start_lock: tokio::sync::Mutex<()>,
    tab_create_lock: tokio::sync::Mutex<()>,
}

/// Daemon-facing browser service. Clone is cheap; clones share the same host and tabs.
#[derive(Clone)]
pub struct BrowserService {
    inner: Arc<ServiceInner>,
}

impl BrowserService {
    /// Real Chrome service. Chrome still starts lazily on the first tab or agent call.
    pub fn new(config: BrowserServiceConfig, signins: Arc<dyn SignIns>) -> Self {
        Self::build(config, signins, None, None)
    }

    /// Test-support constructor using an injected CDP transport.
    pub fn with_cdp(
        config: BrowserServiceConfig,
        cdp: Arc<dyn CdpLink>,
        signins: Arc<dyn SignIns>,
    ) -> Self {
        Self::build(config, signins, Some(cdp), None)
    }

    /// Test-support constructor using an injected transport plus a real contained child, so
    /// shutdown ownership can be tested without a Chrome download.
    #[doc(hidden)]
    pub fn with_cdp_and_child(
        config: BrowserServiceConfig,
        cdp: Arc<dyn CdpLink>,
        signins: Arc<dyn SignIns>,
        child: ContainedChild,
    ) -> Self {
        Self::build(config, signins, Some(cdp), Some(child))
    }

    fn build(
        config: BrowserServiceConfig,
        signins: Arc<dyn SignIns>,
        injected_cdp: Option<Arc<dyn CdpLink>>,
        injected_child: Option<ContainedChild>,
    ) -> Self {
        let tab_base = config.tab_base;
        let inner = Arc::new(ServiceInner {
            config,
            signins,
            state: Mutex::new(ServiceState::new(injected_cdp, injected_child, tab_base)),
            host_start_lock: tokio::sync::Mutex::new(()),
            tab_create_lock: tokio::sync::Mutex::new(()),
        });
        spawn_idle_watcher(&inner);
        BrowserService { inner }
    }

    /// Current derived browser view.
    pub fn view(&self) -> BrowserView {
        let state = lock(&self.inner.state);
        let phase = if let Some(message) = &state.host_crashed {
            BrowserPhase::Crashed {
                message: message.clone(),
            }
        } else if state.host.is_some() {
            BrowserPhase::Running {
                tabs: u32::try_from(state.tabs.len()).unwrap_or(u32::MAX),
            }
        } else if self.inner.config.chrome_binary.is_none() && state.injected_cdp.is_none() {
            BrowserPhase::NotInstalled
        } else {
            BrowserPhase::Ready
        };
        let mut tabs = state
            .tabs
            .values()
            .map(|tab| {
                let tab_state = lock(&tab.state);
                BrowserTabView {
                    id: tab.id,
                    owner: tab.owner,
                    url: tab_state.url.clone(),
                    title: tab_state.title.clone(),
                    control: tab_state.control,
                    device: tab_state.device,
                }
            })
            .collect::<Vec<_>>();
        tabs.sort_by_key(|tab| tab.id);
        BrowserView {
            phase,
            tabs,
            steps: state.steps.tail(VIEW_STEPS),
            installed_version: self.inner.config.installed_version.clone(),
        }
    }

    /// Browser administration. Install performs network IO only in the explicit `Install` arm.
    pub async fn admin(&self, admin: BrowserAdmin) -> Result<BrowserAdminReply, BrowserError> {
        match admin {
            BrowserAdmin::InstallPlan { dest } => install_plan(dest),
            BrowserAdmin::Install {
                dest,
                version,
                c_confirmed,
                session,
            } => {
                if version != CFT_VERSION {
                    return Err(BrowserError::Refused(format!(
                        "install version {version} does not match pinned {CFT_VERSION}"
                    )));
                }
                let data_dir = self.inner.config.data_dir.clone().ok_or_else(|| {
                    BrowserError::Refused("Forge data folder is not configured".into())
                })?;
                let data = DataDir::from_flag(&data_dir)
                    .map_err(|err| BrowserError::Backend(format!("data folder: {err}")))?;
                let installed_by = match session {
                    Some(session) => InstalledBy::Agent {
                        session: session.0.to_string(),
                    },
                    None => InstalledBy::User,
                };
                install_chrome(&data, dest, c_confirmed, installed_by).await
            }
            BrowserAdmin::SetEnabled { project, enabled } => {
                self.inner.check_project(project)?;
                lock(&self.inner.state).enabled = enabled;
                Ok(BrowserAdminReply::Ok)
            }
            BrowserAdmin::CloseTab { tab } => {
                self.close_tab(tab).await?;
                Ok(BrowserAdminReply::Ok)
            }
        }
    }

    /// Open a persistent user tab in the project profile's default context.
    pub async fn open_user_tab(
        &self,
        project: ProjectId,
        url: Option<HttpUrl>,
    ) -> Result<TabId, BrowserError> {
        self.inner.check_project(project)?;
        self.inner.check_running()?;
        if let Some(url) = &url
            && !policy::top_level_url_allowed(url)
        {
            return Err(BrowserError::Refused(
                "browser URLs must be http or https".into(),
            ));
        }
        let tab = self.inner.create_tab(TabOwner::User, url).await?;
        Ok(tab.id)
    }

    /// Navigate one user-controlled tab. This is a trusted local user action, not an agent call.
    pub async fn navigate_user_tab(&self, tab_id: TabId, url: HttpUrl) -> Result<(), BrowserError> {
        self.inner.check_running()?;
        if !policy::top_level_url_allowed(&url) {
            return Err(BrowserError::Refused(
                "browser URLs must be http or https".into(),
            ));
        }
        let tab = self.inner.tab(tab_id)?;
        let _action = tab.action_lock.lock().await;
        if lock(&tab.state).control != Control::User {
            return Err(BrowserError::Refused(
                "browser navigation is accepted only while the user controls the tab".into(),
            ));
        }
        self.inner
            .perform_call(&tab, BrowserCall::Navigate { url: url.clone() })
            .await?;
        self.inner.record_user_step(
            tab_id,
            "browser_navigate",
            format!(
                "Navigate to {}",
                forge_core::browser::strip_url_query_and_fragment(url.as_str())
            ),
        );
        Ok(())
    }

    /// Change one tab's device emulation as a trusted local user action.
    pub async fn set_device(
        &self,
        tab_id: TabId,
        preset: DevicePreset,
    ) -> Result<(), BrowserError> {
        self.inner.check_running()?;
        let tab = self.inner.tab(tab_id)?;
        let _action = tab.action_lock.lock().await;
        self.inner
            .perform_call(&tab, BrowserCall::SetDevice(preset))
            .await?;
        self.inner.record_user_step(
            tab_id,
            "browser_set_device",
            format!("Switch to {preset:?}"),
        );
        Ok(())
    }

    /// Apply one user control command. The transition table is the pure `Control` domain type.
    pub fn control(&self, tab_id: TabId, cmd: ControlCmd) -> Result<Control, BrowserError> {
        let tab = self.inner.tab(tab_id)?;
        let next = {
            let mut state = lock(&tab.state);
            let next = state
                .control
                .apply(cmd)
                .map_err(|err| BrowserError::Refused(err.to_string()))?;
            state.control = next;
            if matches!(next, Control::User | Control::Stopped) {
                state.refs.invalidate();
                state.snapshot_targets.clear();
                state.user_drove = next == Control::User;
            }
            next
        };
        tab.control_notify.notify_one();
        self.inner.record_user_step(
            tab_id,
            "browser_control",
            format!("Browser control {cmd:?}"),
        );
        Ok(next)
    }

    /// Forward user input. Refused unless the user currently owns the tab.
    pub async fn input(&self, tab_id: TabId, input: BrowserInput) -> Result<(), BrowserError> {
        self.inner.check_running()?;
        let tab = self.inner.tab(tab_id)?;
        let (control, touch) = {
            let state = lock(&tab.state);
            (state.control, state.device.spec().touch)
        };
        if control != Control::User {
            return Err(BrowserError::Refused(
                "browser input is accepted only while the user controls the tab".into(),
            ));
        }
        let cdp = self.inner.cdp_if_running()?;
        crate::actions::forward_input(cdp.as_ref(), &tab.cdp_session, input, touch).await?;
        tab.invalidate_refs_after_user_drive();
        Ok(())
    }

    /// Queue trusted user text for the session's next browser result.
    pub fn steer(&self, session: SessionId, text: String) {
        let mut state = lock(&self.inner.state);
        let tab = state
            .tabs
            .values()
            .find(|tab| matches!(tab.owner, TabOwner::Agent { session: owner } if owner == session))
            .cloned();
        let steer_tab = if let Some(tab) = tab {
            {
                let mut tab_state = lock(&tab.state);
                tab_state.steer.push_back(text.clone());
                tab_state.steer_read_at = None;
            }
            state.steps.record(
                session,
                tab.id,
                "browser_steer",
                "Steer the agent",
                StepOutcome::User,
            );
            Some(tab)
        } else {
            state.pending_steer.entry(session).or_default().push(text);
            state.steps.record(
                session,
                TabId(0),
                "browser_steer",
                "Steer the agent",
                StepOutcome::User,
            );
            None
        };
        drop(state);
        if let Some(tab) = steer_tab {
            ServiceInner::broadcast(&tab, BrowserPush::Steer { read_at: None });
        }
    }

    /// Close one tab and dispose its browser context when it has one.
    pub async fn close_tab(&self, tab_id: TabId) -> Result<(), BrowserError> {
        let tab = {
            let mut state = lock(&self.inner.state);
            let tab = state
                .tabs
                .remove(&tab_id)
                .ok_or_else(|| BrowserError::Refused("browser tab not found".into()))?;
            if state.tabs.is_empty() {
                state.empty_since = Some(Instant::now());
            }
            tab
        };
        if let Ok(cdp) = self.inner.cdp_if_running() {
            let _ = crate::actions::send_browser(
                cdp.as_ref(),
                "Target.closeTarget",
                json!({"targetId": tab.target_id}),
            )
            .await;
            if let Some(context) = &tab.browser_context_id {
                let _ = crate::actions::send_browser(
                    cdp.as_ref(),
                    "Target.disposeBrowserContext",
                    json!({"browserContextId": context}),
                )
                .await;
            }
        }
        Ok(())
    }

    /// Shut down the service and kill Chrome's process tree. Agent turns are independent and
    /// are not interrupted by this method.
    pub async fn shutdown(&self) -> Result<(), BrowserError> {
        let (host, injected_child) = {
            let mut state = lock(&self.inner.state);
            state.shutdown = true;
            (state.host.take(), state.injected_child.take())
        };
        if let Some(mut host) = host {
            let cdp = host.cdp.clone();
            let _ = tokio::time::timeout(
                Duration::from_millis(500),
                crate::actions::send_browser(cdp.as_ref(), "Browser.close", json!({})),
            )
            .await;
            host.terminate();
        }
        if let Some(mut child) = injected_child {
            let _ = child.terminate_tree(Duration::from_secs(1));
        }
        Ok(())
    }

    /// Subscribe to page state and latest-wins frames. The initial page snapshot is in
    /// `BrowserSub::snapshot`; later non-frame pushes are in `events` and frames in `frames`.
    pub async fn subscribe(
        &self,
        tab_id: TabId,
        hint: ViewportHint,
    ) -> Result<BrowserSub, BrowserError> {
        self.inner.check_running()?;
        let tab = self.inner.tab(tab_id)?;
        let cdp = self.inner.cdp_if_running()?;
        let (id, snapshot, events_rx, frames_rx, should_start) = {
            let mut service_state = lock(&self.inner.state);
            let id = service_state.next_subscriber;
            service_state.next_subscriber = service_state.next_subscriber.saturating_add(1);
            let mut tab_state = lock(&tab.state);
            tab_state.viewport = hint;
            let initial_frame = tab_state.latest_frame.clone();
            let (events_tx, events_rx) = mpsc::channel(SUB_EVENTS_CAP);
            let (frames_tx, frames_rx) = watch::channel(initial_frame);
            let should_start = !tab_state.screencast_active;
            tab_state.subscribers.insert(
                id,
                Subscriber {
                    events: events_tx,
                    frames: frames_tx,
                },
            );
            (
                id,
                tab_state.page_push(),
                events_rx,
                frames_rx,
                should_start,
            )
        };
        if should_start {
            let started = crate::actions::send(
                cdp.as_ref(),
                &tab.cdp_session,
                "Page.startScreencast",
                json!({
                    "format":"jpeg",
                    "quality":60,
                    "maxWidth":hint.width,
                    "maxHeight":hint.height,
                    "everyNthFrame":1,
                }),
            )
            .await;
            if let Err(err) = started {
                lock(&tab.state).subscribers.remove(&id);
                return Err(err);
            }
            lock(&tab.state).screencast_active = true;
        }
        Ok(BrowserSub {
            snapshot,
            events: events_rx,
            frames: frames_rx,
            inner: self.inner.clone(),
            tab: tab_id,
            id,
        })
    }

    /// Start recording frames and steps for one tab.
    pub async fn start_recording(&self, tab_id: TabId) -> Result<(), BrowserError> {
        let tab = self.inner.tab(tab_id)?;
        let recorder = crate::record::Recorder::start(&self.inner.config.project_root, tab_id)
            .map_err(|err| BrowserError::Backend(format!("start recording: {err}")))?;
        lock(&tab.state).recording = Some(recorder);
        self.inner.ensure_screencast_for_recording(&tab).await
    }

    /// Stop recording and write `steps.json`.
    pub async fn stop_recording(&self, tab_id: TabId) -> Result<PathBuf, BrowserError> {
        let tab = self.inner.tab(tab_id)?;
        let recorder = lock(&tab.state)
            .recording
            .take()
            .ok_or_else(|| BrowserError::Refused("browser tab is not recording".into()))?;
        let steps = lock(&self.inner.state).steps.tail(usize::MAX);
        let dir = recorder
            .finish(&steps)
            .map_err(|err| BrowserError::Backend(format!("finish recording: {err}")))?;
        if lock(&tab.state).subscribers.is_empty() {
            self.inner.stop_screencast(&tab).await;
        }
        Ok(dir)
    }

    /// One agent browser action.
    pub async fn call(&self, who: Caller, call: BrowserCall) -> Result<BrowserReply, BrowserError> {
        self.inner.check_running()?;
        let Caller::Agent { session, access } = who;
        if !lock(&self.inner.state).enabled {
            return Err(BrowserError::Refused(
                "browser tools are disabled for this project".into(),
            ));
        }
        if !access.allows(&call) {
            return Err(BrowserError::Refused(
                "browser access does not permit this call".into(),
            ));
        }
        let tab = self.inner.ensure_agent_tab(session).await?;
        let _action = tab.action_lock.lock().await;
        let (tool, what) = describe(&call);
        let result = async {
            self.inner.wait_for_agent_control(&tab).await?;
            self.inner.perform_call(&tab, call).await
        }
        .await;
        let outcome = if result.is_ok() {
            StepOutcome::Ok
        } else {
            StepOutcome::Failed
        };
        {
            let mut state = lock(&self.inner.state);
            state.steps.record(session, tab.id, tool, what, outcome);
        }
        result.map(|reply| self.inner.finish_reply(&tab, reply))
    }
}

/// One tab subscription. Dropping it counts as unsubscribing; the last drop stops screencast
/// unless recording is active.
pub struct BrowserSub {
    /// Atomic page snapshot at subscribe time.
    pub snapshot: BrowserPush,
    /// Bounded ephemeral non-frame pushes. When full, old pushes are dropped.
    pub events: mpsc::Receiver<BrowserPush>,
    /// Latest-wins frame slot. Reading never blocks and older frames are overwritten.
    pub frames: watch::Receiver<Option<BrowserPush>>,
    inner: Arc<ServiceInner>,
    tab: TabId,
    id: u64,
}

impl Drop for BrowserSub {
    fn drop(&mut self) {
        self.inner.drop_subscriber(self.tab, self.id);
    }
}

impl ServiceInner {
    fn check_project(&self, project: ProjectId) -> Result<(), BrowserError> {
        if project == self.config.project {
            Ok(())
        } else {
            Err(BrowserError::Refused(
                "browser service project mismatch".into(),
            ))
        }
    }

    fn check_running(&self) -> Result<(), BrowserError> {
        if lock(&self.state).shutdown {
            Err(BrowserError::Backend("browser service is shut down".into()))
        } else {
            Ok(())
        }
    }

    fn tab(&self, tab_id: TabId) -> Result<Arc<TabHandle>, BrowserError> {
        lock(&self.state)
            .tabs
            .get(&tab_id)
            .cloned()
            .ok_or_else(|| BrowserError::Refused("browser tab not found".into()))
    }

    fn cdp_if_running(&self) -> Result<Arc<dyn CdpLink>, BrowserError> {
        let state = lock(&self.state);
        state
            .host
            .as_ref()
            .map(|host| host.cdp.clone())
            .or_else(|| state.injected_cdp.clone())
            .ok_or_else(|| BrowserError::Backend("browser host is not running".into()))
    }

    fn record_user_step(&self, tab: TabId, tool: &str, what: String) {
        lock(&self.state)
            .steps
            .record(SessionId(0), tab, tool, what, StepOutcome::User);
    }

    async fn ensure_host(self: &Arc<Self>) -> Result<Arc<dyn CdpLink>, BrowserError> {
        let _starting = self.host_start_lock.lock().await;
        {
            let mut state = lock(&self.state);
            if let Some(host) = state.host.as_mut() {
                if !host.child_exited() {
                    return Ok(host.cdp.clone());
                }
                state.host_crashed = Some("Chrome exited".into());
                state.host = None;
                if state.restart_used {
                    return Err(BrowserError::Backend(
                        "Chrome crashed twice; not restarting again".into(),
                    ));
                }
                state.restart_used = true;
                state.restart_notice = Some("Chrome crashed and was restarted once".into());
            }
        }

        let injected_cdp = lock(&self.state).injected_cdp.clone();
        let mut host = if let Some(cdp) = injected_cdp {
            let child = lock(&self.state).injected_child.take();
            Host::injected(cdp, child)
        } else {
            let binary = self
                .config
                .chrome_binary
                .clone()
                .ok_or(BrowserError::NotInstalled)?;
            Host::launch(&self.config.project_root, &binary).await?
        };
        let cdp = host.cdp.clone();
        crate::actions::send_browser(
            cdp.as_ref(),
            "Browser.setDownloadBehavior",
            json!({"behavior": policy::download_behavior()}),
        )
        .await?;
        crate::actions::send_browser(
            cdp.as_ref(),
            "Target.setDiscoverTargets",
            json!({"discover": true}),
        )
        .await?;
        host.event_task = Some(spawn_event_pump(self, cdp.clone()));
        lock(&self.state).host = Some(host);
        Ok(cdp)
    }

    async fn ensure_agent_tab(
        self: &Arc<Self>,
        session: SessionId,
    ) -> Result<Arc<TabHandle>, BrowserError> {
        if let Some(tab) = lock(&self.state)
            .tabs
            .values()
            .find(|tab| matches!(tab.owner, TabOwner::Agent { session: owner } if owner == session))
            .cloned()
        {
            return Ok(tab);
        }
        let _creating = self.tab_create_lock.lock().await;
        if let Some(tab) = lock(&self.state)
            .tabs
            .values()
            .find(|tab| matches!(tab.owner, TabOwner::Agent { session: owner } if owner == session))
            .cloned()
        {
            return Ok(tab);
        }
        let tab = self.create_tab(TabOwner::Agent { session }, None).await?;
        let pending = lock(&self.state)
            .pending_steer
            .remove(&session)
            .unwrap_or_default();
        if !pending.is_empty() {
            let mut tab_state = lock(&tab.state);
            for text in pending {
                tab_state.steer.push_back(text);
            }
        }
        Ok(tab)
    }

    async fn create_tab(
        self: &Arc<Self>,
        owner: TabOwner,
        initial_url: Option<HttpUrl>,
    ) -> Result<Arc<TabHandle>, BrowserError> {
        let cdp = self.ensure_host().await?;
        let browser_context_id = if matches!(owner, TabOwner::Agent { .. }) {
            let context = crate::actions::send_browser(
                cdp.as_ref(),
                "Target.createBrowserContext",
                json!({}),
            )
            .await?;
            Some(
                context
                    .get("browserContextId")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| {
                        BrowserError::Backend("createBrowserContext returned no id".into())
                    })?
                    .to_owned(),
            )
        } else {
            None
        };
        let url = initial_url
            .as_ref()
            .map(|url| url.as_str().to_owned())
            .unwrap_or_else(|| "about:blank".into());
        let mut target_params = json!({"url": url});
        if let Some(context) = &browser_context_id {
            target_params["browserContextId"] = serde_json::Value::String(context.clone());
        }
        let target =
            crate::actions::send_browser(cdp.as_ref(), "Target.createTarget", target_params)
                .await?;
        let target_id = target
            .get("targetId")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| BrowserError::Backend("createTarget returned no id".into()))?
            .to_owned();
        let attached = crate::actions::send_browser(
            cdp.as_ref(),
            "Target.attachToTarget",
            json!({"targetId": target_id, "flatten": true}),
        )
        .await?;
        let session = CdpSession(
            attached
                .get("sessionId")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| BrowserError::Backend("attachToTarget returned no session".into()))?
                .to_owned(),
        );
        let tab_id = {
            let mut state = lock(&self.state);
            let id = TabId(state.next_tab);
            state.next_tab = state.next_tab.saturating_add(1);
            state.empty_since = None;
            id
        };
        let tab = Arc::new(TabHandle::new(
            tab_id,
            owner,
            session,
            target_id,
            browser_context_id,
        ));
        self.initialize_tab(cdp.as_ref(), &tab).await?;
        if let Some(url) = initial_url {
            let mut state = lock(&tab.state);
            state.url = url.as_str().to_owned();
        }
        lock(&self.state).tabs.insert(tab_id, tab.clone());
        Ok(tab)
    }

    async fn initialize_tab(
        &self,
        cdp: &dyn CdpLink,
        tab: &Arc<TabHandle>,
    ) -> Result<(), BrowserError> {
        for method in [
            "Page.enable",
            "Runtime.enable",
            "Network.enable",
            "DOM.enable",
            "Accessibility.enable",
        ] {
            crate::actions::send(cdp, &tab.cdp_session, method, json!({})).await?;
        }
        crate::actions::send(
            cdp,
            &tab.cdp_session,
            "Page.setInterceptFileChooserDialog",
            json!({"enabled": true}),
        )
        .await?;
        let device = lock(&tab.state).device;
        crate::actions::set_device(cdp, &tab.cdp_session, device).await
    }

    async fn wait_for_agent_control(&self, tab: &Arc<TabHandle>) -> Result<(), BrowserError> {
        let started = Instant::now();
        loop {
            let notified = tab.control_notify.notified();
            let control = lock(&tab.state).control;
            match control {
                Control::Agent => return Ok(()),
                Control::Stopped => return Err(BrowserError::Stopped),
                Control::Paused | Control::User => {
                    let elapsed = started.elapsed();
                    if elapsed >= self.config.pause_budget {
                        return Err(BrowserError::Paused);
                    }
                    let remaining = self.config.pause_budget - elapsed;
                    // Notification is the fast path; the short timeout is a deliberate
                    // fallback so a control change can never be missed by a registration race.
                    let _ =
                        tokio::time::timeout(remaining.min(Duration::from_millis(10)), notified)
                            .await;
                }
            }
        }
    }

    fn target_for(
        &self,
        tab: &Arc<TabHandle>,
        reference: &Ref,
    ) -> Result<crate::snapshot::SnapshotTarget, BrowserError> {
        let state = lock(&tab.state);
        state
            .refs
            .validate(reference)
            .map_err(|err| BrowserError::Refused(err.to_string()))?;
        state
            .snapshot_targets
            .get(reference.as_str())
            .cloned()
            .ok_or_else(|| {
                BrowserError::Refused("element reference has no target in the snapshot".into())
            })
    }

    fn invalidate_refs(tab: &Arc<TabHandle>) {
        let mut state = lock(&tab.state);
        state.refs.invalidate();
        state.snapshot_targets.clear();
    }

    async fn perform_call(
        self: &Arc<Self>,
        tab: &Arc<TabHandle>,
        call: BrowserCall,
    ) -> Result<BrowserReply, BrowserError> {
        let cdp = self.cdp_if_running()?;
        let cdp = cdp.as_ref();
        match call {
            BrowserCall::Navigate { url } => {
                if !policy::top_level_url_allowed(&url) {
                    return Err(BrowserError::Refused(
                        "browser URLs must be http or https".into(),
                    ));
                }
                crate::actions::navigate(
                    cdp,
                    &tab.cdp_session,
                    url.as_str(),
                    self.config.settle_quiet,
                )
                .await?;
                {
                    let mut state = lock(&tab.state);
                    state.url = url.as_str().to_owned();
                    state.loading = false;
                }
                Self::invalidate_refs(tab);
                Ok(BrowserReply::Text {
                    text: format!("Navigated to {}", url.as_str()),
                    note: None,
                })
            }
            BrowserCall::Back => {
                let text =
                    crate::actions::back(cdp, &tab.cdp_session, self.config.settle_quiet).await?;
                Self::invalidate_refs(tab);
                Ok(BrowserReply::Text { text, note: None })
            }
            BrowserCall::Snapshot => {
                let compact =
                    crate::actions::snapshot(cdp, &tab.cdp_session, &tab.redactor).await?;
                let mut state = lock(&tab.state);
                state.refs.replace(compact.refs.clone());
                state.snapshot_targets = compact.targets.clone();
                drop(state);
                Ok(BrowserReply::Text {
                    text: compact.text,
                    note: None,
                })
            }
            BrowserCall::Click { target } => {
                let target_state = self.target_for(tab, &target)?;
                let touch = lock(&tab.state).device.spec().touch;
                crate::actions::click_target(
                    cdp,
                    &tab.cdp_session,
                    &target_state,
                    touch,
                    self.config.settle_quiet,
                )
                .await?;
                Self::invalidate_refs(tab);
                Ok(BrowserReply::Text {
                    text: format!("Clicked [{}]", target.as_str()),
                    note: None,
                })
            }
            BrowserCall::Type {
                target,
                text,
                submit,
            } => {
                let target_state = self.target_for(tab, &target)?;
                let touch = lock(&tab.state).device.spec().touch;
                tab.redactor.add_secret(text.clone());
                crate::actions::type_target(
                    cdp,
                    &tab.cdp_session,
                    &target_state,
                    &text,
                    submit,
                    touch,
                    self.config.settle_quiet,
                )
                .await?;
                Self::invalidate_refs(tab);
                Ok(BrowserReply::Text {
                    text: format!("Typed into [{}]", target.as_str()),
                    note: None,
                })
            }
            BrowserCall::PressKey { key } => {
                crate::actions::press_key(
                    cdp,
                    &tab.cdp_session,
                    key.as_str(),
                    self.config.settle_quiet,
                )
                .await?;
                Self::invalidate_refs(tab);
                Ok(BrowserReply::Text {
                    text: format!("Pressed {}", key.as_str()),
                    note: None,
                })
            }
            BrowserCall::WaitFor { what, timeout_s } => {
                let target = match &what {
                    forge_core::browser::WaitTarget::Element { target, .. } => {
                        Some(self.target_for(tab, target)?)
                    }
                    _ => None,
                };
                let text = crate::actions::wait_for(
                    cdp,
                    &tab.cdp_session,
                    &what,
                    timeout_s,
                    target.as_ref(),
                    self.config.settle_quiet,
                )
                .await?;
                Ok(BrowserReply::Text { text, note: None })
            }
            BrowserCall::Assert(assertion) => {
                let target = match &assertion {
                    Assertion::Element { target, .. } => Some(self.target_for(tab, target)?),
                    _ => None,
                };
                let page = crate::actions::evaluate_state(cdp, &tab.cdp_session).await?;
                let (passed, actual) =
                    crate::actions::evaluate_assertion(&assertion, &page, target.as_ref());
                Ok(BrowserReply::Assert {
                    passed,
                    actual: tab.redactor.redact(actual),
                })
            }
            BrowserCall::Screenshot { full_page } => {
                let (png_path, png) = crate::actions::screenshot(
                    cdp,
                    &tab.cdp_session,
                    &self.config.project_root,
                    full_page,
                )
                .await?;
                Ok(BrowserReply::Shot { png_path, png })
            }
            BrowserCall::Console { since } => {
                let lines = lock(&tab.state).console_since(since);
                let text = if lines.is_empty() {
                    "console is empty".into()
                } else {
                    lines
                        .into_iter()
                        .map(|line| format!("{} {}: {}", line.seq, line.level, line.text))
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                Ok(BrowserReply::Text {
                    text: tab.redactor.redact(text),
                    note: None,
                })
            }
            BrowserCall::Network { since } => {
                let rows = lock(&tab.state).network_since(since);
                let text = if rows.is_empty() {
                    "network log is empty".into()
                } else {
                    rows.into_iter()
                        .map(|row| {
                            let mut line = format!(
                                "{} {} {} status={} type={} ms={} size={}",
                                row.seq,
                                row.method,
                                row.url,
                                row.status.map(|s| s.to_string()).unwrap_or("?".into()),
                                row.kind,
                                row.ms.map(|s| s.to_string()).unwrap_or("?".into()),
                                row.size.map(|s| s.to_string()).unwrap_or("?".into()),
                            );
                            if let Some(error) = row.error {
                                line.push_str(&format!(" error={error}"));
                            }
                            line
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                Ok(BrowserReply::Text {
                    text: tab.redactor.redact(text),
                    note: None,
                })
            }
            BrowserCall::SetDevice(device) => {
                crate::actions::set_device(cdp, &tab.cdp_session, device).await?;
                lock(&tab.state).device = device;
                Ok(BrowserReply::Text {
                    text: format!("Device preset is {device:?}"),
                    note: None,
                })
            }
            BrowserCall::SignIn { label } => {
                let origin = {
                    let state = lock(&tab.state);
                    url::Url::parse(&state.url)
                        .ok()
                        .and_then(|url| url.origin().ascii_serialization().into())
                        .unwrap_or_else(|| state.url.clone())
                };
                let labels = self.signins.labels(&origin);
                if labels.is_empty() || !labels.iter().any(|known| known == &label) {
                    return Err(BrowserError::Refused(format!(
                        "no saved sign-in named {label} is available for {origin}"
                    )));
                }
                let tap = SecretTap::new(cdp, tab.redactor.clone());
                self.signins
                    .inject(&tap, tab.cdp_session.clone(), &label)
                    .await
                    .map_err(|err| BrowserError::Backend(err.to_string()))?;
                Self::invalidate_refs(tab);
                Ok(BrowserReply::Text {
                    text: format!("Used saved sign-in {label}"),
                    note: None,
                })
            }
        }
    }

    fn finish_reply(&self, tab: &Arc<TabHandle>, reply: BrowserReply) -> BrowserReply {
        match reply {
            BrowserReply::Text { mut text, note } => {
                let (steer, steer_read_at) = {
                    let mut state = lock(&tab.state);
                    let steer = state.steer.pop_front();
                    let read_at = if steer.is_some() && state.steer.is_empty() {
                        let read_at = now_ms();
                        state.steer_read_at = Some(read_at);
                        Some(read_at)
                    } else {
                        None
                    };
                    (steer, read_at)
                };
                if let Some(read_at) = steer_read_at {
                    ServiceInner::broadcast(
                        tab,
                        BrowserPush::Steer {
                            read_at: Some(read_at),
                        },
                    );
                }
                let restart = lock(&self.state).restart_notice.take();
                let user_drove = {
                    let mut state = lock(&tab.state);
                    if state.user_drove {
                        state.user_drove = false;
                        Some("User drove the page; element references were invalidated".to_owned())
                    } else {
                        None
                    }
                };
                let mut notes = Vec::new();
                if let Some(note) = restart {
                    notes.push(note);
                }
                if let Some(note) = user_drove {
                    notes.push(note);
                }
                if let Some(steer) = steer {
                    text = format!(
                        "[User steer] {steer}
{text}"
                    );
                }
                if let Some(note) = note {
                    notes.push(note);
                }
                BrowserReply::Text {
                    text: tab.redactor.redact(text),
                    note: if notes.is_empty() {
                        None
                    } else {
                        Some(notes.join("; "))
                    },
                }
            }
            BrowserReply::Assert { passed, actual } => BrowserReply::Assert {
                passed,
                actual: tab.redactor.redact(actual),
            },
            BrowserReply::Shot { png_path, png } => BrowserReply::Shot { png_path, png },
        }
    }

    async fn ensure_screencast_for_recording(
        &self,
        tab: &Arc<TabHandle>,
    ) -> Result<(), BrowserError> {
        if lock(&tab.state).screencast_active {
            return Ok(());
        }
        let cdp = self.cdp_if_running()?;
        let hint = lock(&tab.state).viewport;
        crate::actions::send(
            cdp.as_ref(),
            &tab.cdp_session,
            "Page.startScreencast",
            json!({
                "format":"jpeg",
                "quality":60,
                "maxWidth":hint.width,
                "maxHeight":hint.height,
                "everyNthFrame":1,
            }),
        )
        .await?;
        lock(&tab.state).screencast_active = true;
        Ok(())
    }

    async fn stop_screencast(&self, tab: &Arc<TabHandle>) {
        if !lock(&tab.state).screencast_active {
            return;
        }
        if let Ok(cdp) = self.cdp_if_running() {
            let _ = crate::actions::send(
                cdp.as_ref(),
                &tab.cdp_session,
                "Page.stopScreencast",
                json!({}),
            )
            .await;
        }
        lock(&tab.state).screencast_active = false;
    }

    fn drop_subscriber(self: &Arc<Self>, tab_id: TabId, subscriber: u64) {
        let (tab, should_stop) = {
            let Ok(tab) = self.tab(tab_id) else {
                return;
            };
            let should_stop = {
                let mut state = lock(&tab.state);
                state.subscribers.remove(&subscriber);
                state.subscribers.is_empty() && state.screencast_active && state.recording.is_none()
            };
            (tab, should_stop)
        };
        if should_stop && let Ok(handle) = tokio::runtime::Handle::try_current() {
            let inner = self.clone();
            handle.spawn(async move {
                inner.stop_screencast(&tab).await;
            });
        }
    }

    fn tab_by_session(&self, session: &CdpSession) -> Option<Arc<TabHandle>> {
        lock(&self.state)
            .tabs
            .values()
            .find(|tab| tab.cdp_session == *session)
            .cloned()
    }

    fn tab_by_target(&self, target_id: &str) -> Option<Arc<TabHandle>> {
        lock(&self.state)
            .tabs
            .values()
            .find(|tab| tab.target_id == target_id)
            .cloned()
    }

    fn broadcast(tab: &Arc<TabHandle>, push: BrowserPush) {
        let subscribers = lock(&tab.state)
            .subscribers
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for subscriber in subscribers {
            let _ = subscriber.events.try_send(push.clone());
        }
    }

    async fn handle_frame(
        &self,
        cdp: &dyn CdpLink,
        tab: &Arc<TabHandle>,
        params: serde_json::Value,
    ) {
        let Some(encoded) = params.get("data").and_then(serde_json::Value::as_str) else {
            return;
        };
        let Ok(jpeg) = base64::engine::general_purpose::STANDARD.decode(encoded) else {
            return;
        };
        let seq = params
            .get("sessionId")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let metadata = params
            .get("metadata")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let width = metadata
            .get("deviceWidth")
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(lock(&tab.state).viewport.width);
        let height = metadata
            .get("deviceHeight")
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(lock(&tab.state).viewport.height);
        let push = frame_push(seq, width, height, jpeg);
        let (senders, frame_for_recording) = {
            let mut state = lock(&tab.state);
            state.latest_frame = Some(push.clone());
            if let BrowserPush::Frame { jpeg, .. } = &push
                && let Some(recorder) = state.recording.as_mut()
            {
                let _ = recorder.record_frame(jpeg);
            }
            let senders = state
                .subscribers
                .values()
                .map(|subscriber| subscriber.frames.clone())
                .collect::<Vec<_>>();
            (senders, push)
        };
        for sender in senders {
            sender.send_replace(Some(frame_for_recording.clone()));
        }
        let ack = params
            .get("sessionId")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let _ = cdp
            .send(
                Some(tab.cdp_session.clone()),
                "Page.screencastFrameAck",
                json!({"sessionId": ack}),
            )
            .await;
    }

    fn handle_console(&self, tab: &Arc<TabHandle>, params: &serde_json::Value) {
        let level = params
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("log")
            .to_owned();
        let text = params
            .get("args")
            .and_then(serde_json::Value::as_array)
            .map(|args| {
                args.iter()
                    .map(|arg| {
                        arg.get("value")
                            .and_then(serde_json::Value::as_str)
                            .or_else(|| arg.get("description").and_then(serde_json::Value::as_str))
                            .unwrap_or("")
                            .to_owned()
                    })
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        let text = tab.redactor.redact(text);
        let line = {
            let mut state = lock(&tab.state);
            state.push_console(level, text);
            state.console.back().cloned()
        };
        if let Some(line) = line {
            Self::broadcast(tab, BrowserPush::Console(line));
        }
    }

    fn handle_network(&self, tab: &Arc<TabHandle>, method: &str, params: &serde_json::Value) {
        match method {
            "Network.requestWillBeSent" => {
                let Some(request_id) = params.get("requestId").and_then(serde_json::Value::as_str)
                else {
                    return;
                };
                let request = params
                    .get("request")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let url = request
                    .get("url")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                let url = tab.redactor.redact(policy::mask_url_secrets(url));
                let pending = crate::tab::PendingNetwork {
                    method: request
                        .get("method")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("GET")
                        .to_owned(),
                    url,
                    kind: params
                        .get("type")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("other")
                        .to_owned(),
                    started_ms: now_ms(),
                    status: None,
                };
                lock(&tab.state).insert_pending_network(request_id.to_owned(), pending);
            }
            "Network.responseReceived" => {
                let Some(request_id) = params.get("requestId").and_then(serde_json::Value::as_str)
                else {
                    return;
                };
                let response = params
                    .get("response")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let status = response
                    .get("status")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|value| u16::try_from(value).ok());
                let kind = params
                    .get("type")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned);
                let mut state = lock(&tab.state);
                if let Some(pending) = state.pending_network.get_mut(request_id) {
                    pending.status = status;
                    if let Some(kind) = kind {
                        pending.kind = kind;
                    }
                }
            }
            "Network.loadingFinished" | "Network.loadingFailed" => {
                let Some(request_id) = params.get("requestId").and_then(serde_json::Value::as_str)
                else {
                    return;
                };
                let failed = method == "Network.loadingFailed";
                let size = if failed {
                    None
                } else {
                    params
                        .get("encodedDataLength")
                        .and_then(serde_json::Value::as_u64)
                };
                let error = if failed {
                    Some(
                        params
                            .get("errorText")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("loading failed")
                            .to_owned(),
                    )
                } else {
                    None
                };
                let row = {
                    let mut state = lock(&tab.state);
                    state.pending_network.remove(request_id).map(|pending| {
                        let seq = state.next_network_seq();
                        forge_core::browser::NetworkRow {
                            seq,
                            at_ms: now_ms(),
                            method: pending.method,
                            url: pending.url,
                            status: pending.status,
                            error,
                            kind: pending.kind,
                            ms: u32::try_from((now_ms() - pending.started_ms).max(0)).ok(),
                            size,
                        }
                    })
                };
                if let Some(row) = row {
                    lock(&tab.state).push_network(row.clone());
                    Self::broadcast(tab, BrowserPush::Net(row));
                }
            }
            _ => {}
        }
    }

    async fn handle_page_event(
        &self,
        cdp: &dyn CdpLink,
        tab: &Arc<TabHandle>,
        method: &str,
        params: &serde_json::Value,
    ) {
        let mut changed = false;
        match method {
            "Page.frameStartedLoading" => {
                lock(&tab.state).loading = true;
                changed = true;
            }
            "Page.loadEventFired" => {
                lock(&tab.state).loading = false;
                changed = true;
            }
            "Page.frameNavigated" => {
                let frame = params
                    .get("frame")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let top_level = frame.get("parentId").is_none();
                if top_level {
                    let url = frame
                        .get("url")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    {
                        let mut state = lock(&tab.state);
                        state.url = url;
                        state.loading = false;
                        state.refs.invalidate();
                        state.snapshot_targets.clear();
                    }
                    let can_back = crate::actions::send(
                        cdp,
                        &tab.cdp_session,
                        "Page.getNavigationHistory",
                        json!({}),
                    )
                    .await
                    .ok()
                    .and_then(|history| {
                        history
                            .get("currentIndex")
                            .and_then(serde_json::Value::as_i64)
                    })
                    .unwrap_or(0)
                        > 0;
                    lock(&tab.state).can_back = can_back;
                    changed = true;
                }
            }
            _ => {}
        }
        if changed {
            Self::broadcast(tab, tab.page_snapshot());
        }
    }

    async fn handle_popup(
        &self,
        cdp: &dyn CdpLink,
        params: &serde_json::Value,
    ) -> Result<(), BrowserError> {
        let info = params
            .get("targetInfo")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        if info.get("type").and_then(serde_json::Value::as_str) != Some("page") {
            return Ok(());
        }
        let Some(opener) = info.get("openerId").and_then(serde_json::Value::as_str) else {
            return Ok(());
        };
        let Some(tab) = self.tab_by_target(opener) else {
            return Ok(());
        };
        let popup_id = info
            .get("targetId")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let url = info
            .get("url")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if !popup_id.is_empty() {
            let _ = crate::actions::send_browser(
                cdp,
                "Target.closeTarget",
                json!({"targetId": popup_id}),
            )
            .await;
        }
        if let Ok(url) = HttpUrl::new(url) {
            crate::actions::navigate(
                cdp,
                &tab.cdp_session,
                url.as_str(),
                self.config.settle_quiet,
            )
            .await?;
            lock(&tab.state).url = url.as_str().to_owned();
            Self::invalidate_refs(&tab);
        }
        Ok(())
    }

    async fn handle_cdp_event(self: &Arc<Self>, cdp: &dyn CdpLink, event: CdpEvent) {
        if event.method == "Target.targetCreated" {
            let _ = self.handle_popup(cdp, &event.params).await;
            return;
        }
        if event.method == "Target.targetInfoChanged" {
            let info = event
                .params
                .get("targetInfo")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            if let Some(target_id) = info.get("targetId").and_then(serde_json::Value::as_str)
                && let Some(tab) = self.tab_by_target(target_id)
            {
                let mut state = lock(&tab.state);
                if let Some(title) = info.get("title").and_then(serde_json::Value::as_str) {
                    state.title = title.to_owned();
                }
                if let Some(url) = info.get("url").and_then(serde_json::Value::as_str) {
                    state.url = url.to_owned();
                }
                drop(state);
                Self::broadcast(&tab, tab.page_snapshot());
            }
            return;
        }
        let Some(session) = event.session else {
            return;
        };
        let Some(tab) = self.tab_by_session(&session) else {
            return;
        };
        match event.method.as_str() {
            "Page.screencastFrame" => self.handle_frame(cdp, &tab, event.params).await,
            "Runtime.consoleAPICalled" => self.handle_console(&tab, &event.params),
            "Network.requestWillBeSent"
            | "Network.responseReceived"
            | "Network.loadingFinished"
            | "Network.loadingFailed" => {
                self.handle_network(&tab, event.method.as_str(), &event.params);
            }
            "Page.frameStartedLoading" | "Page.loadEventFired" | "Page.frameNavigated" => {
                self.handle_page_event(cdp, &tab, event.method.as_str(), &event.params)
                    .await;
            }
            "Page.javascriptDialogOpening" => {
                let message = event
                    .params
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("JavaScript dialog");
                {
                    let mut state = lock(&tab.state);
                    state.push_console("dialog", format!("dismissed: {message}"));
                }
                let _ = cdp
                    .send(
                        Some(tab.cdp_session.clone()),
                        "Page.handleJavaScriptDialog",
                        json!({"accept": false}),
                    )
                    .await;
            }
            "Page.fileChooserOpened" => {
                let mut state = lock(&tab.state);
                state.push_console("file", "file chooser refused");
            }
            "Runtime.exceptionThrown" => {
                let text = event
                    .params
                    .get("exceptionDetails")
                    .and_then(|details| details.get("text"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("page exception");
                let mut state = lock(&tab.state);
                state.push_console("error", tab.redactor.redact(text));
            }
            _ => {}
        }
    }
}

fn spawn_event_pump(
    inner: &Arc<ServiceInner>,
    cdp: Arc<dyn CdpLink>,
) -> tokio::task::JoinHandle<()> {
    let mut events = cdp.events();
    let weak = Arc::downgrade(inner);
    tokio::spawn(async move {
        while let Some(event) = events.next().await {
            let Some(inner) = weak.upgrade() else {
                break;
            };
            inner.handle_cdp_event(cdp.as_ref(), event).await;
        }
    })
}

fn spawn_idle_watcher(inner: &Arc<ServiceInner>) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let weak = Arc::downgrade(inner);
    let timeout = inner.config.idle_timeout;
    if timeout.is_zero() {
        return;
    }
    handle.spawn(async move {
        let tick = timeout
            .min(Duration::from_secs(1))
            .max(Duration::from_millis(10));
        loop {
            tokio::time::sleep(tick).await;
            let Some(inner) = weak.upgrade() else {
                break;
            };
            if lock(&inner.state).shutdown {
                break;
            }
            let host = {
                let mut state = lock(&inner.state);
                if state.host.is_some() && state.tabs.is_empty() {
                    let empty_since = state.empty_since.get_or_insert_with(Instant::now);
                    if empty_since.elapsed() >= timeout {
                        state.host.take()
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            drop(host);
        }
    });
}
