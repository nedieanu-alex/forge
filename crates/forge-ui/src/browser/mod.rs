//! Agent-browser view state, UI-side port and canvas panels.
//!
//! The port is deliberately separate from `agent::AgentPort`: browser frames are high-volume
//! ephemeral data and must never share the agent event drain's ordering or budget.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::time::Duration;

use egui::ColorImage;
use forge_core::browser::{
    BrowserStep, BrowserTabView, BrowserView, ConsoleLine, Control, ControlCmd, DevicePreset,
    HttpUrl, NetworkRow, StepOutcome, TabId, TabOwner,
};
use forge_core::ipc_browser::{BrowserAdminReply, BrowserServiceReply, ViewportHint};
use forge_core::{ProjectId, SessionId, UnixMs};

pub mod devtools;
pub mod install;
pub mod page;
pub mod side;
pub mod tab_strip;
pub mod toolbar;

pub use install::{
    BrowserInstallDialog, BrowserInstallPlan, install_ready, phase_to_install_state,
};
pub use page::{ViewportHintDebouncer, device_letterbox, map_to_page};
pub use toolbar::{ControlButtons, control_buttons, control_label, may_forward_input};

/// Correlates a browser command with its later outcome.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BrowserCommandId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserPortOperation {
    View,
    Control,
    Input,
    Steer,
    OpenUserTab,
    CloseTab,
    Navigate,
    SetDevice,
    InstallPlan,
    Install,
}

/// Something the browser UI can apply after a frame-bounded drain.
#[derive(Clone, Debug)]
pub enum BrowserPortEvent {
    View(BrowserView),
    /// The newest decoded frame for one tab. Older frames never reach the UI.
    Frame {
        tab: TabId,
        seq: u64,
        image: ColorImage,
    },
    Console {
        tab: TabId,
        line: ConsoleLine,
    },
    Network {
        tab: TabId,
        row: NetworkRow,
    },
    Steer {
        session: SessionId,
        read_at: Option<UnixMs>,
    },
    Command {
        id: BrowserCommandId,
        operation: BrowserPortOperation,
        result: Result<BrowserServiceReply, String>,
    },
}

/// What the browser UI needs from the app-side browser link. Every method is fire-and-forget;
/// replies and pushes arrive through `drain_events` so the UI thread never waits on IPC.
pub trait BrowserPort: Send + 'static {
    fn view(&mut self, project: ProjectId) -> BrowserCommandId;
    fn control(&mut self, tab: TabId, cmd: ControlCmd) -> BrowserCommandId;
    /// Forward user input. The UI sends this only while the tab is user-controlled.
    fn input(&mut self, tab: TabId, input: forge_core::browser::BrowserInput);
    /// Steer the owning agent before its next browser result.
    fn steer(&mut self, session: SessionId, text: String) -> BrowserCommandId;
    fn open_user_tab(&mut self, project: ProjectId, url: Option<HttpUrl>) -> BrowserCommandId;
    fn close_tab(&mut self, tab: TabId) -> BrowserCommandId;
    /// Navigate one user-controlled tab.
    fn navigate(&mut self, tab: TabId, url: HttpUrl) -> BrowserCommandId;
    fn set_device(&mut self, tab: TabId, preset: DevicePreset) -> BrowserCommandId;
    /// Plan an install into a user-chosen folder. No network or disk write happens here.
    fn install_plan(&mut self, dest: PathBuf) -> BrowserCommandId;
    fn install(&mut self, dest: PathBuf, version: String, c_confirmed: bool) -> BrowserCommandId;
    /// Subscribe to one tab's page state and frames at a desired physical pixel size.
    fn subscribe(&mut self, tab: TabId, hint: ViewportHint);
    fn unsubscribe(&mut self, tab: TabId);
    /// Drain at most one frame's worth of events.
    fn drain_events(&mut self, budget: Duration) -> Vec<BrowserPortEvent>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordedBrowserCommand {
    View {
        project: ProjectId,
    },
    Control {
        tab: TabId,
        cmd: ControlCmd,
    },
    Input {
        tab: TabId,
        input: forge_core::browser::BrowserInput,
    },
    Steer {
        session: SessionId,
        text: String,
    },
    OpenUserTab {
        project: ProjectId,
        url: Option<HttpUrl>,
    },
    CloseTab {
        tab: TabId,
    },
    Navigate {
        tab: TabId,
        url: HttpUrl,
    },
    SetDevice {
        tab: TabId,
        preset: DevicePreset,
    },
    InstallPlan {
        dest: PathBuf,
    },
    Install {
        dest: PathBuf,
        version: String,
        c_confirmed: bool,
    },
    Subscribe {
        tab: TabId,
        hint: ViewportHint,
    },
    Unsubscribe {
        tab: TabId,
    },
}

/// In-memory browser port for headless tests and screenshots. Its view and frames are sample
/// data when constructed with `sample`; the real app never uses this port.
pub struct FakeBrowserPort {
    view: BrowserView,
    events: VecDeque<BrowserPortEvent>,
    recorded: Vec<RecordedBrowserCommand>,
    next: u64,
}

impl FakeBrowserPort {
    pub fn new() -> Self {
        Self {
            view: BrowserView {
                phase: forge_core::browser::BrowserPhase::NotInstalled,
                tabs: Vec::new(),
                steps: Vec::new(),
                installed_version: None,
            },
            events: VecDeque::new(),
            recorded: Vec::new(),
            next: 0,
        }
    }

    /// Canvas-shaped sample data, clearly sample data and used only by tests/screenshots.
    pub fn sample() -> Self {
        let session = SessionId(2);
        let first = TabId(1);
        let second = TabId(2);
        let user = TabId(3);
        let at = 17 * 3_600_000 + 41 * 60_000;
        let step = |seq, offset: i64, tool: &str, what: &str, outcome| BrowserStep {
            seq,
            at_ms: at + offset,
            session,
            tab: first,
            tool: tool.to_owned(),
            what: what.to_owned(),
            outcome,
        };
        let mut fake = Self::new();
        fake.view = BrowserView {
            phase: forge_core::browser::BrowserPhase::Running { tabs: 3 },
            tabs: vec![
                BrowserTabView {
                    id: first,
                    owner: TabOwner::Agent { session },
                    url: "http://localhost:3000/blog?page=2".to_owned(),
                    title: "Head 2 · localhost:3000/blog".to_owned(),
                    control: Control::Agent,
                    device: DevicePreset::Desktop,
                },
                BrowserTabView {
                    id: second,
                    owner: TabOwner::Agent {
                        session: SessionId(4),
                    },
                    url: "https://nedware.ro".to_owned(),
                    title: "SEO bot · nedware.ro".to_owned(),
                    control: Control::Agent,
                    device: DevicePreset::Desktop,
                },
                BrowserTabView {
                    id: user,
                    owner: TabOwner::User,
                    url: "https://example.com".to_owned(),
                    title: "My tab · example.com".to_owned(),
                    control: Control::User,
                    device: DevicePreset::Desktop,
                },
            ],
            steps: vec![
                step(1, 0, "navigate", "localhost:3000/blog", StepOutcome::Ok),
                step(
                    2,
                    2_000,
                    "read_page",
                    "10 posts, pager found",
                    StepOutcome::Ok,
                ),
                step(3, 5_000, "click", "\"2\" in the pager", StepOutcome::Ok),
                step(4, 9_000, "assert", "URL has ?page=2", StepOutcome::Ok),
                step(5, 12_000, "screenshot", "desktop, 1440 px", StepOutcome::Ok),
                step(
                    6,
                    16_000,
                    "console",
                    "1 warning (image size)",
                    StepOutcome::Info,
                ),
                step(7, 20_000, "click", "\"Next →\"", StepOutcome::Failed),
            ],
            installed_version: Some("158.0.8127.107".to_owned()),
        };
        fake
    }

    pub fn with_view(mut self, view: BrowserView) -> Self {
        self.view = view;
        self
    }

    /// Queue an event as if the link thread had produced it.
    pub fn push_event(&mut self, event: BrowserPortEvent) {
        self.events.push_back(event);
    }

    pub fn push_frame(&mut self, tab: TabId, seq: u64, image: ColorImage) {
        self.push_event(BrowserPortEvent::Frame { tab, seq, image });
    }

    pub fn recorded(&self) -> &[RecordedBrowserCommand] {
        &self.recorded
    }

    fn id(&mut self) -> BrowserCommandId {
        self.next += 1;
        BrowserCommandId(self.next)
    }
}

impl Default for FakeBrowserPort {
    fn default() -> Self {
        Self::new()
    }
}

impl BrowserPort for FakeBrowserPort {
    fn view(&mut self, project: ProjectId) -> BrowserCommandId {
        self.recorded.push(RecordedBrowserCommand::View { project });
        self.events
            .push_back(BrowserPortEvent::View(self.view.clone()));
        self.id()
    }

    fn control(&mut self, tab: TabId, cmd: ControlCmd) -> BrowserCommandId {
        self.recorded
            .push(RecordedBrowserCommand::Control { tab, cmd });
        if let Some(row) = self.view.tabs.iter_mut().find(|row| row.id == tab)
            && let Ok(control) = row.control.apply(cmd)
        {
            row.control = control;
        }
        self.id()
    }

    fn input(&mut self, tab: TabId, input: forge_core::browser::BrowserInput) {
        self.recorded
            .push(RecordedBrowserCommand::Input { tab, input });
    }

    fn steer(&mut self, session: SessionId, text: String) -> BrowserCommandId {
        self.recorded
            .push(RecordedBrowserCommand::Steer { session, text });
        self.id()
    }

    fn open_user_tab(&mut self, project: ProjectId, url: Option<HttpUrl>) -> BrowserCommandId {
        self.recorded
            .push(RecordedBrowserCommand::OpenUserTab { project, url });
        self.id()
    }

    fn close_tab(&mut self, tab: TabId) -> BrowserCommandId {
        self.recorded.push(RecordedBrowserCommand::CloseTab { tab });
        self.view.tabs.retain(|row| row.id != tab);
        self.id()
    }

    fn navigate(&mut self, tab: TabId, url: HttpUrl) -> BrowserCommandId {
        if let Some(row) = self.view.tabs.iter_mut().find(|row| row.id == tab) {
            row.url = url.as_str().to_owned();
        }
        self.recorded
            .push(RecordedBrowserCommand::Navigate { tab, url });
        self.id()
    }

    fn set_device(&mut self, tab: TabId, preset: DevicePreset) -> BrowserCommandId {
        if let Some(row) = self.view.tabs.iter_mut().find(|row| row.id == tab) {
            row.device = preset;
        }
        self.recorded
            .push(RecordedBrowserCommand::SetDevice { tab, preset });
        self.id()
    }

    fn install_plan(&mut self, dest: PathBuf) -> BrowserCommandId {
        self.recorded
            .push(RecordedBrowserCommand::InstallPlan { dest });
        self.id()
    }

    fn install(&mut self, dest: PathBuf, version: String, c_confirmed: bool) -> BrowserCommandId {
        self.recorded.push(RecordedBrowserCommand::Install {
            dest,
            version,
            c_confirmed,
        });
        self.id()
    }

    fn subscribe(&mut self, tab: TabId, hint: ViewportHint) {
        self.recorded
            .push(RecordedBrowserCommand::Subscribe { tab, hint });
    }

    fn unsubscribe(&mut self, tab: TabId) {
        self.recorded
            .push(RecordedBrowserCommand::Unsubscribe { tab });
    }

    fn drain_events(&mut self, _budget: Duration) -> Vec<BrowserPortEvent> {
        self.events.drain(..).collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DevtoolsTab {
    #[default]
    Console,
    /// Redacted network rows.
    Network,
    /// The agent snapshot tree approximation.
    Elements,
    Recording,
}

impl DevtoolsTab {
    /// Every tab in canvas order.
    pub const ALL: [DevtoolsTab; 4] = [
        DevtoolsTab::Console,
        DevtoolsTab::Network,
        DevtoolsTab::Elements,
        DevtoolsTab::Recording,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DevtoolsTab::Console => "Console",
            DevtoolsTab::Network => "Network",
            DevtoolsTab::Elements => "Elements",
            DevtoolsTab::Recording => "Recording",
        }
    }
}

/// Agent-tabs or My-tabs segment of the browser view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrowserTabSegment {
    #[default]
    Agent,
    /// Persistent user tabs.
    User,
}

impl BrowserTabSegment {
    pub fn contains(self, tab: &BrowserTabView) -> bool {
        match self {
            BrowserTabSegment::Agent => matches!(tab.owner, TabOwner::Agent { .. }),
            BrowserTabSegment::User => matches!(tab.owner, TabOwner::User),
        }
    }
}

/// Count agent-owned and user-owned tabs for the title-bar segmented control.
pub fn tab_segment_counts(view: &BrowserView) -> (usize, usize) {
    let agent = view
        .tabs
        .iter()
        .filter(|tab| matches!(tab.owner, TabOwner::Agent { .. }))
        .count();
    (agent, view.tabs.len().saturating_sub(agent))
}

#[derive(Clone, Debug)]
pub struct TabFrame {
    pub seq: u64,
    pub image: ColorImage,
}

/// Latest-frame inbox. Replacement is latest-wins; repaint is a single dirty bit for a whole
/// drain, so a burst of frames never causes a burst of repaints.
#[derive(Default)]
pub struct FrameInbox {
    frames: BTreeMap<TabId, TabFrame>,
    dirty: bool,
}

impl FrameInbox {
    /// Insert a frame when it is newer than the retained one. Returns whether it won.
    pub fn insert(&mut self, tab: TabId, seq: u64, image: ColorImage) -> bool {
        if self.frames.get(&tab).is_some_and(|frame| frame.seq > seq) {
            return false;
        }
        self.frames.insert(tab, TabFrame { seq, image });
        self.dirty = true;
        true
    }

    pub fn get(&self, tab: TabId) -> Option<&TabFrame> {
        self.frames.get(&tab)
    }

    /// Whether at least one frame arrived since the last repaint request.
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }
}

/// Mouse-move coalescing. The first move goes out immediately, later moves inside a 16 ms
/// window collapse to the newest position, and the next due flush emits only that position.
#[derive(Default)]
pub struct MoveCoalescer {
    pending: Option<(i32, i32)>,
    last_emit_ms: Option<u64>,
    last_position: Option<(i32, i32)>,
}

impl MoveCoalescer {
    /// Offer one move at `now_ms`; returns a move only when the 16 ms window allows it.
    pub fn push(
        &mut self,
        x: i32,
        y: i32,
        now_ms: u64,
    ) -> Option<forge_core::browser::BrowserInput> {
        let position = (x, y);
        if self.pending == Some(position)
            || (self.pending.is_none() && self.last_position == Some(position))
        {
            return None;
        }
        self.pending = Some(position);
        let due = self
            .last_emit_ms
            .is_none_or(|last| now_ms.saturating_sub(last) >= 16);
        if !due {
            return None;
        }
        self.flush(now_ms)
    }

    /// Emit the newest pending move now.
    pub fn flush(&mut self, now_ms: u64) -> Option<forge_core::browser::BrowserInput> {
        let (x, y) = self.pending.take()?;
        self.last_emit_ms = Some(now_ms);
        self.last_position = Some((x, y));
        Some(forge_core::browser::BrowserInput::Move { x, y })
    }

    /// Flush a pending move when its 16 ms window has elapsed, even if no new move arrived.
    pub fn tick(&mut self, now_ms: u64) -> Option<forge_core::browser::BrowserInput> {
        let due = self
            .last_emit_ms
            .is_none_or(|last| now_ms.saturating_sub(last) >= 16);
        if due { self.flush(now_ms) } else { None }
    }
}

/// Local UI state of the main-area browser view. The daemon/browser service stays the truth;
/// this is render state, newest frames, drafts and ephemeral panes.
pub struct BrowserPane {
    pub view: BrowserView,
    pub segment: BrowserTabSegment,
    pub selected: Option<TabId>,
    pub frames: FrameInbox,
    pub textures: HashMap<TabId, egui::TextureHandle>,
    pub console: BTreeMap<TabId, Vec<ConsoleLine>>,
    pub network: BTreeMap<TabId, Vec<NetworkRow>>,
    pub devtools: DevtoolsTab,
    pub steer_draft: String,
    pub steer_reads: HashMap<SessionId, UnixMs>,
    pub install: BrowserInstallDialog,
    pub install_open: bool,
    pub address_draft: String,
    pub address_tab: Option<TabId>,
    pub blocked_notice: Option<String>,
    pub coalescer: MoveCoalescer,
    pub viewport_hints: ViewportHintDebouncer,
    pub subscribed_tab: Option<TabId>,
    /// Whether a project is open; without one there is no browser to reach. Set by the shell.
    pub project_open: bool,
    view_requested: bool,
    view_received: bool,
    /// Why the last view request failed, shown with Retry instead of a spinner.
    view_error: Option<String>,
    /// egui time the current wait for a view started.
    view_wait_since: Option<f64>,
}

/// How long the pane waits for its first view before it offers Retry.
pub const VIEW_TIMEOUT_S: f64 = 10.0;

impl BrowserPane {
    pub fn new() -> Self {
        Self {
            view: BrowserView {
                phase: forge_core::browser::BrowserPhase::NotInstalled,
                tabs: Vec::new(),
                steps: Vec::new(),
                installed_version: None,
            },
            segment: BrowserTabSegment::Agent,
            selected: None,
            frames: FrameInbox::default(),
            textures: HashMap::new(),
            console: BTreeMap::new(),
            network: BTreeMap::new(),
            devtools: DevtoolsTab::Console,
            steer_draft: String::new(),
            steer_reads: HashMap::new(),
            install: BrowserInstallDialog::default(),
            install_open: false,
            address_draft: String::new(),
            address_tab: None,
            blocked_notice: None,
            coalescer: MoveCoalescer::default(),
            viewport_hints: ViewportHintDebouncer::default(),
            subscribed_tab: None,
            project_open: true,
            view_requested: false,
            view_received: false,
            view_error: None,
            view_wait_since: None,
        }
    }

    /// Sample browser pane for headless tests and screenshots only.
    pub fn sample() -> Self {
        let mut pane = Self::new();
        let fake = FakeBrowserPort::sample();
        pane.apply_events(vec![BrowserPortEvent::View(fake.view.clone())]);
        pane.console.insert(
            TabId(1),
            vec![
                ConsoleLine {
                    seq: 1,
                    at_ms: 17 * 3_600_000 + 42 * 60_000 + 8_000,
                    level: "log".to_owned(),
                    text: "GET /blog?page=2 → 200 · 182 ms".to_owned(),
                },
                ConsoleLine {
                    seq: 2,
                    at_ms: 17 * 3_600_000 + 42 * 60_000 + 8_000,
                    level: "log".to_owned(),
                    text: "No console errors".to_owned(),
                },
                ConsoleLine {
                    seq: 3,
                    at_ms: 17 * 3_600_000 + 42 * 60_000 + 9_000,
                    level: "warn".to_owned(),
                    text: "warn: image /img/post-7.jpg has no width/height".to_owned(),
                },
            ],
        );
        pane
    }

    pub fn tab_counts(&self) -> (usize, usize) {
        tab_segment_counts(&self.view)
    }

    pub fn segment_tabs(&self) -> Vec<&BrowserTabView> {
        self.view
            .tabs
            .iter()
            .filter(|tab| self.segment.contains(tab))
            .collect()
    }

    /// The selected tab, repairing selection when the segment or tab set changed.
    pub fn selected_tab(&mut self) -> Option<BrowserTabView> {
        let valid = self
            .selected
            .and_then(|id| self.view.tabs.iter().find(|tab| tab.id == id))
            .filter(|tab| self.segment.contains(tab))
            .cloned();
        if valid.is_none() {
            self.selected = self.segment_tabs().first().map(|tab| tab.id);
        }
        let selected = self.selected?;
        self.view
            .tabs
            .iter()
            .find(|tab| tab.id == selected)
            .cloned()
    }

    /// Apply a bounded batch of port events. Returns whether a repaint is needed for frames.
    pub fn apply_events(&mut self, events: Vec<BrowserPortEvent>) -> bool {
        for event in events {
            match event {
                BrowserPortEvent::View(view) => {
                    self.view = view;
                    self.view_received = true;
                    self.view_error = None;
                    self.view_wait_since = None;
                }
                BrowserPortEvent::Frame { tab, seq, image } => {
                    self.frames.insert(tab, seq, image);
                }
                BrowserPortEvent::Console { tab, line } => {
                    let lines = self.console.entry(tab).or_default();
                    lines.push(line);
                    if lines.len() > 200 {
                        let drop = lines.len() - 200;
                        lines.drain(..drop);
                    }
                }
                BrowserPortEvent::Network { tab, row } => {
                    let rows = self.network.entry(tab).or_default();
                    rows.push(row);
                    if rows.len() > 200 {
                        let drop = rows.len() - 200;
                        rows.drain(..drop);
                    }
                }
                BrowserPortEvent::Steer {
                    session, read_at, ..
                } => {
                    if let Some(read_at) = read_at {
                        self.steer_reads.insert(session, read_at);
                    } else {
                        self.steer_reads.remove(&session);
                    }
                }
                BrowserPortEvent::Command {
                    operation, result, ..
                } => match (operation, result) {
                    (
                        BrowserPortOperation::InstallPlan,
                        Ok(BrowserServiceReply::Admin {
                            reply:
                                BrowserAdminReply::Plan {
                                    version,
                                    url,
                                    size,
                                    dest,
                                    sha256,
                                },
                        }),
                    ) => {
                        self.install.plan = Some(BrowserInstallPlan {
                            version,
                            url,
                            size,
                            dest,
                            sha256,
                        });
                        self.install.error = None;
                    }
                    (
                        BrowserPortOperation::Install,
                        Ok(BrowserServiceReply::Admin {
                            reply: BrowserAdminReply::Installed { .. },
                        }),
                    ) => {
                        self.install.installing = false;
                        self.install.error = None;
                        self.install_open = false;
                    }
                    (
                        BrowserPortOperation::InstallPlan | BrowserPortOperation::Install,
                        Err(error),
                    ) => {
                        self.install.installing = false;
                        self.install.error = Some(error);
                    }
                    (BrowserPortOperation::View, Err(error)) => {
                        if !self.view_received {
                            self.view_error = Some(error);
                        }
                    }
                    (BrowserPortOperation::OpenUserTab, Ok(BrowserServiceReply::Tab { tab })) => {
                        // Show the tab `+` just opened.
                        self.segment = BrowserTabSegment::User;
                        self.selected = Some(tab);
                        self.blocked_notice = None;
                    }
                    (operation, Err(error)) => {
                        self.blocked_notice = Some(command_failure_text(operation, &error));
                    }
                    _ => {}
                },
            }
        }
        self.frames.take_dirty()
    }

    /// Ask for the view again (Retry, or the pane was reopened). A view already on screen
    /// stays there until the fresh one arrives.
    pub fn refresh_view(&mut self) {
        self.view_requested = false;
        self.view_error = None;
        self.view_wait_since = None;
    }

    pub fn take_view_needed(&mut self) -> bool {
        if self.view_requested {
            false
        } else {
            self.view_requested = true;
            true
        }
    }
}

impl Default for BrowserPane {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserAction {
    Control {
        tab: TabId,
        cmd: ControlCmd,
    },
    Input {
        tab: TabId,
        input: forge_core::browser::BrowserInput,
    },
    Steer {
        session: SessionId,
        text: String,
    },
    OpenUserTab,
    CloseTab {
        tab: TabId,
    },
    Navigate {
        tab: TabId,
        url: HttpUrl,
    },
    SetDevice {
        tab: TabId,
        preset: DevicePreset,
    },
    Subscribe {
        tab: TabId,
        hint: ViewportHint,
    },
    Unsubscribe {
        tab: TabId,
    },
    PickInstallFolder,
    InstallPlan {
        dest: PathBuf,
    },
    Install {
        dest: PathBuf,
        version: String,
        c_confirmed: bool,
    },
}

#[derive(Clone, Debug, Default)]
pub struct BrowserOutput {
    pub actions: Vec<BrowserAction>,
}

/// Unix milliseconds as the canvas's compact HH:MM:SS clock, in UTC.
pub fn clock_hms(at_ms: UnixMs) -> String {
    let seconds = at_ms.div_euclid(1_000).rem_euclid(86_400);
    let h = seconds / 3_600;
    let m = (seconds % 3_600) / 60;
    let s = seconds % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

/// The steer line under the input. Pure because its copy is a state table.
pub fn steer_status(read_at: Option<UnixMs>) -> String {
    match read_at {
        None => "not read yet".to_owned(),
        Some(at) => format!("read {}", clock_hms(at)),
    }
}

pub fn show_browser(
    ui: &mut egui::Ui,
    theme: &crate::theme::Theme,
    pane: &mut BrowserPane,
) -> BrowserOutput {
    let mut out = BrowserOutput::default();
    if !pane.view_received {
        show_waiting(ui, theme, pane);
        return out;
    }
    if matches!(
        pane.view.phase,
        forge_core::browser::BrowserPhase::NotInstalled
    ) {
        install::show_not_installed(ui, theme, pane, &mut out);
        return out;
    }
    if let forge_core::browser::BrowserPhase::Installing { pct } = pane.view.phase {
        install::show_installing(ui, theme, pct);
        return out;
    }

    let rect = ui.max_rect();
    let side_w = theme.sizes.browser_panel.min(rect.width() / 2.0);
    let main_rect =
        egui::Rect::from_min_max(rect.min, egui::pos2(rect.right() - side_w, rect.bottom()));
    let side_rect = egui::Rect::from_min_max(egui::pos2(main_rect.right(), rect.top()), rect.max);
    ui.painter().rect_filled(main_rect, 0.0, theme.colors.bg);
    ui.painter().rect_filled(side_rect, 0.0, theme.colors.panel);
    ui.painter().vline(
        side_rect.left(),
        side_rect.y_range(),
        egui::Stroke::new(1.0, theme.colors.border),
    );

    let mut main_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(main_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    main_ui.shrink_clip_rect(main_rect);
    show_browser_main(&mut main_ui, theme, pane, &mut out);

    let mut side_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(side_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    side_ui.shrink_clip_rect(side_rect);
    side::show_side(&mut side_ui, theme, pane, &mut out);
    out
}

/// What the pane shows before its first view: never an endless spinner.
#[derive(Clone, Debug, PartialEq)]
pub enum WaitingState {
    NoProject,
    Connecting { retry_in_s: f64 },
    Failed(String),
    TimedOut,
}

/// Decide the waiting state at egui time `now`; starts the wait clock on first call.
pub fn waiting_state(pane: &mut BrowserPane, now: f64) -> WaitingState {
    if !pane.project_open {
        return WaitingState::NoProject;
    }
    if let Some(error) = &pane.view_error {
        return WaitingState::Failed(error.clone());
    }
    let since = *pane.view_wait_since.get_or_insert(now);
    let waited = now - since;
    if waited >= VIEW_TIMEOUT_S {
        WaitingState::TimedOut
    } else {
        WaitingState::Connecting {
            retry_in_s: VIEW_TIMEOUT_S - waited,
        }
    }
}

fn show_waiting(ui: &mut egui::Ui, theme: &crate::theme::Theme, pane: &mut BrowserPane) {
    let c = theme.colors;
    let now = ui.input(|input| input.time);
    let state = waiting_state(pane, now);
    let (title, detail, retry) = match &state {
        WaitingState::NoProject => (
            "No project open".to_owned(),
            "Open a project to use the agent browser.".to_owned(),
            false,
        ),
        WaitingState::Connecting { retry_in_s } => {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(retry_in_s.max(0.1)));
            (
                "Connecting to the browser…".to_owned(),
                String::new(),
                false,
            )
        }
        WaitingState::Failed(error) => ("Can't reach the browser".to_owned(), error.clone(), true),
        WaitingState::TimedOut => (
            "The browser isn't answering".to_owned(),
            format!(
                "No reply from the Forge daemon after {} seconds.",
                VIEW_TIMEOUT_S as u32
            ),
            true,
        ),
    };
    ui.centered_and_justified(|ui| {
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new(title)
                    .font(crate::theme::font_regular(theme.text.page_title))
                    .color(if retry { c.text } else { c.text_muted }),
            );
            if !detail.is_empty() {
                ui.add_space(theme.space.s8);
                ui.label(
                    egui::RichText::new(detail)
                        .font(crate::theme::font_regular(theme.text.base))
                        .color(c.text_muted),
                );
            }
            if retry {
                ui.add_space(theme.space.s16);
                if install::small_button(ui, theme, "Retry", true, true).clicked() {
                    pane.refresh_view();
                }
            }
        });
    });
}

pub fn command_failure_text(operation: BrowserPortOperation, error: &str) -> String {
    let what = match operation {
        BrowserPortOperation::OpenUserTab => "Couldn't open a tab",
        BrowserPortOperation::CloseTab => "Couldn't close the tab",
        BrowserPortOperation::Navigate => "Couldn't open that address",
        BrowserPortOperation::SetDevice => "Couldn't switch the device",
        BrowserPortOperation::Steer => "Couldn't send the note to the agent",
        BrowserPortOperation::Control | BrowserPortOperation::Input => return error.to_owned(),
        BrowserPortOperation::View
        | BrowserPortOperation::InstallPlan
        | BrowserPortOperation::Install => "Browser request failed",
    };
    format!("{what}: {error}")
}

fn show_browser_main(
    ui: &mut egui::Ui,
    theme: &crate::theme::Theme,
    pane: &mut BrowserPane,
    out: &mut BrowserOutput,
) {
    let rect = ui.max_rect();
    let tab_h = theme.sizes.tab_bar + theme.space.s8;
    let toolbar_h = theme.sizes.title_bar + theme.space.s10;
    let dev_h = theme.sizes.browser_devtools.min(rect.height() / 3.0);
    let page_top = rect.top() + tab_h + toolbar_h;
    let page_bottom = rect.bottom() - dev_h;
    let tab_rect = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.top() + tab_h));
    let toolbar_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left(), tab_rect.bottom()),
        egui::pos2(rect.right(), page_top),
    );
    let page_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left(), toolbar_rect.bottom()),
        egui::pos2(rect.right(), page_bottom),
    );
    let dev_rect = egui::Rect::from_min_max(egui::pos2(rect.left(), page_rect.bottom()), rect.max);

    let mut tab_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(tab_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Max)),
    );
    tab_ui.shrink_clip_rect(tab_rect);
    tab_strip::show_tab_strip(&mut tab_ui, theme, pane, out);

    let mut toolbar_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(toolbar_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    toolbar_ui.shrink_clip_rect(toolbar_rect);
    toolbar::show_toolbar(&mut toolbar_ui, theme, pane, out);

    let mut page_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(page_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    page_ui.shrink_clip_rect(page_rect);
    page::show_page(&mut page_ui, theme, pane, out);

    let mut dev_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(dev_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    dev_ui.shrink_clip_rect(dev_rect);
    devtools::show_devtools(&mut dev_ui, theme, pane);

    ui.painter().hline(
        rect.x_range(),
        tab_rect.bottom(),
        egui::Stroke::new(1.0, theme.colors.border),
    );
    ui.painter().hline(
        rect.x_range(),
        toolbar_rect.bottom(),
        egui::Stroke::new(1.0, theme.colors.border),
    );
    ui.painter().hline(
        rect.x_range(),
        dev_rect.top(),
        egui::Stroke::new(1.0, theme.colors.border),
    );
}
