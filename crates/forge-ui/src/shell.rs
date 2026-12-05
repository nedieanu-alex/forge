//! The window shell: merged title bar, sessions pane, transcript region, Heads pane and status bar.
//!
//! The real app is driven by the daemon-backed `AgentPort`; sample data is used only by
//! `--screenshot` and headless tests.

use std::path::PathBuf;
use std::time::Duration;

use egui::{CentralPanel, Color32, CornerRadius, Frame, Margin, Panel, RichText, Stroke, Ui};
use forge_core::agent::{AgentMode, SessionPatch, SessionStatus};
use forge_core::{SessionId, now_ms};

use crate::agent::state::AgentState;
use crate::agent::{AgentPort, PortEvent};
use crate::browser::{BrowserAction, BrowserOutput, BrowserPane, BrowserPort, show_browser};
use crate::composer::{ComposerOutput, show_composer};
use crate::copy;
use crate::heads::diff_view::show_diff_view;
use crate::heads_panel::{HeadsAction, head_action_call, show_heads_panel};
use crate::ide::{
    IdeAction, IdeLayout, IdeProject, LayoutMode, PanelVisibility, ProjectLayoutState,
};
use crate::index_chip::IndexAction;
use crate::index_install::{InstallAction, InstallDialog, show_install_dialog};
use crate::popups::{self, DialogChoice};
use crate::sample::sample_state;
use crate::sessions::{SessionsOutput, show_sessions};
use crate::status_bar::show_status_bar;
use crate::theme::{Theme, font_medium, font_regular, font_semibold};
use crate::title_bar::{TitleBarInput, TitleBarOutput, title_bar};
use crate::transcript::{TranscriptAction, show_transcript};

/// Below this width the Heads pane collapses so the transcript keeps a usable minimum.
const RIGHT_PANEL_BREAKPOINT: f32 = 1180.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppKind {
    /// The IDE / agent workspace.
    #[default]
    Code,
    Seo,
    Automations,
}

impl AppKind {
    /// Every app, in title-bar order.
    pub const ALL: [AppKind; 3] = [AppKind::Code, AppKind::Seo, AppKind::Automations];

    pub fn label(self) -> &'static str {
        match self {
            AppKind::Code => copy::APP_CODE,
            AppKind::Seo => copy::APP_SEO,
            AppKind::Automations => copy::APP_AUTOMATIONS,
        }
    }

    pub fn empty_state(self) -> &'static str {
        match self {
            AppKind::Code => copy::EMPTY_CODE,
            AppKind::Seo => copy::EMPTY_SEO,
            AppKind::Automations => copy::EMPTY_AUTOMATIONS,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ShellOutput {
    pub title_bar: TitleBarOutput,
    pub app: AppKind,
    /// Sessions pane geometry, absent when hidden.
    pub left: Option<egui::Rect>,
    pub center: egui::Rect,
    /// Heads pane geometry, absent when hidden.
    pub right: Option<egui::Rect>,
    pub status_bar: egui::Rect,
}

pub struct Shell {
    theme: Theme,
    app: AppKind,
    mode: LayoutMode,
    left_visible: bool,
    bottom_visible: bool,
    right_visible: bool,
    ide: IdeLayout,
    layout_project_root: Option<PathBuf>,
    layout_was_resizing: bool,
    /// Sample mode: screenshots and headless tests only. Never set in the real app.
    sample_mode: bool,
    state: AgentState,
    port: Option<Box<dyn AgentPort>>,
    browser_port: Option<Box<dyn BrowserPort>>,
    browser: Option<BrowserPane>,
    /// The browser pane while it is closed: reopening keeps its tabs, notices and frames and
    /// asks for a fresh view instead of starting from "Connecting…".
    browser_hidden: Option<BrowserPane>,
    native_covered: bool,
    native_problem: Option<String>,
    filter: String,
    open_folder_clicked: bool,
    attach_clicked: bool,
    /// A turn approval that should go out once: (session, plan turn n).
    pending_approve: Option<(SessionId, u32)>,
    index_dest_clicked: bool,
    /// Sample-screenshot hook: keep the index chip popup open every frame.
    sample_index_popup: bool,
    /// The composer shown while a project is open and no session is selected. Sending from it
    /// creates a session, then sends the draft there.
    draft: DraftSession,
}

#[derive(Default)]
struct DraftSession {
    ui: crate::agent::state::SessionUi,
    settings: forge_core::agent::SessionSettings,
    /// The create command whose reply receives this draft.
    creating: Option<crate::agent::PortCommandId>,
}

/// A tool-install suggestion on the same drive as the project. Windows has drives; macOS does
/// not, so there the dialog asks instead of inventing a folder under the per-user data folder.
#[cfg(windows)]
fn project_drive_tools(root: &std::path::Path) -> Option<PathBuf> {
    use std::path::{Component, Prefix};

    let Some(Component::Prefix(prefix)) = root.components().next() else {
        return None;
    };
    let letter = match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
        _ => return None,
    };
    let drive = PathBuf::from(format!("{}:\\", letter as char));
    Some(drive.join("ForgeTools"))
}

#[cfg(not(windows))]
fn project_drive_tools(_root: &std::path::Path) -> Option<PathBuf> {
    None
}

impl Shell {
    /// Install fonts, image loaders and the Forge Dark theme on `ctx`.
    pub fn new(ctx: &egui::Context) -> Self {
        egui_extras::install_image_loaders(ctx);
        Theme::install_fonts(ctx);
        let theme = Theme::forge_dark();
        theme.apply(ctx);
        let ide = IdeLayout::new(&theme);
        Self {
            theme,
            app: AppKind::default(),
            mode: LayoutMode::default(),
            left_visible: true,
            bottom_visible: true,
            right_visible: true,
            ide,
            layout_project_root: None,
            layout_was_resizing: false,
            sample_mode: false,
            state: AgentState::default(),
            port: None,
            browser_port: None,
            browser: None,
            browser_hidden: None,
            native_covered: false,
            native_problem: None,
            filter: String::new(),
            open_folder_clicked: false,
            attach_clicked: false,
            pending_approve: None,
            index_dest_clicked: false,
            sample_index_popup: false,
            draft: DraftSession::default(),
        }
    }

    /// Attach the agent bridge. Events drain inside a per-frame budget, so the UI thread
    /// never waits on IPC.
    pub fn set_port(&mut self, port: Box<dyn AgentPort>) {
        self.port = Some(port);
    }

    /// Attach the browser bridge. Browser frames and control state drain independently of the
    /// agent bridge so a screencast cannot starve session events.
    pub fn set_browser_port(&mut self, port: Box<dyn BrowserPort>) {
        self.browser_port = Some(port);
    }

    pub fn browser_native_page(&self) -> Option<crate::browser::NativePage> {
        self.browser.as_ref().and_then(|pane| pane.native_page)
    }

    pub fn drive_context(&self) -> crate::drive::DriveContext {
        let project = self.state.project.as_ref();
        let title = match project {
            Some(project) => format!("Forge — {}", project.name),
            None => "Forge".to_owned(),
        };
        let web_views = self
            .browser_native_page()
            .filter(|_| !self.native_covered)
            .map(|page| (format!("browser tab {}", page.tab.0), page.rect))
            .into_iter()
            .collect();
        crate::drive::DriveContext {
            project: project.map(|project| project.id),
            title,
            web_views,
        }
    }

    pub fn set_browser_native_state(&mut self, covered: bool, problem: Option<String>) {
        self.native_covered = covered;
        self.native_problem = problem;
    }

    /// Open the sample browser view. Used only by the hidden screenshot path and tests.
    pub fn open_sample_browser(&mut self) {
        if self.sample_mode {
            self.browser = Some(BrowserPane::sample());
        }
    }

    /// Browser pane state, for tests.
    pub fn browser_pane(&self) -> Option<&BrowserPane> {
        self.browser.as_ref()
    }

    /// Mutable browser pane state, for tests.
    pub fn browser_pane_mut(&mut self) -> Option<&mut BrowserPane> {
        self.browser.as_mut()
    }

    /// A shell preloaded with the sample session, used only by headless tests and screenshots.
    pub fn new_sample(ctx: &egui::Context) -> Self {
        let mut shell = Self::new(ctx);
        shell.sample_mode = true;
        shell.state = sample_state();
        shell
    }

    /// Keep the index chip popup open. Used only by the hidden screenshot path.
    pub fn open_sample_index_popup(&mut self) {
        if self.sample_mode {
            self.sample_index_popup = true;
        }
    }

    /// Open the sample head diff. Used only by the hidden screenshot path.
    pub fn open_sample_heads_diff(&mut self) {
        if self.sample_mode {
            self.state.diff_view = Some(crate::sample::sample_diff_view());
        }
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Open a project folder through the port (and remember nothing here; the app saves the
    /// choice in the store kv).
    pub fn open_project(&mut self, root: PathBuf) {
        self.save_project_layout();
        if let Some(port) = &mut self.port {
            port.save_last_project(root.clone());
            port.open_project(root);
        }
    }

    /// The state, for tests.
    pub fn agent_state(&self) -> &AgentState {
        &self.state
    }

    /// Mutable state access, for tests.
    pub fn agent_state_mut(&mut self) -> &mut AgentState {
        &mut self.state
    }

    /// The active Code layout, for tests and the screenshot harness.
    pub fn layout_mode(&self) -> LayoutMode {
        self.mode
    }

    /// Show or hide the left panel, as the title bar's layout button does.
    pub fn set_left_panel_visible(&mut self, visible: bool) {
        self.left_visible = visible;
    }

    /// Switch the Code layout, persisting it for the current project.
    pub fn set_layout_mode(&mut self, mode: LayoutMode) {
        if self.mode != mode {
            self.mode = mode;
            self.save_project_layout();
        }
    }

    /// Switch the IDE sidebar to source control. The headless screenshot harness uses this;
    /// the real app reaches it through the activity bar.
    pub fn show_source_control(&mut self) {
        self.ide.show_source_control();
    }

    /// Open a file in the IDE editor. Tests use this to put the shell in the same state
    /// as an Explorer click before driving real egui input events.
    #[doc(hidden)]
    pub fn open_ide_file_for_test(&mut self, path: PathBuf) -> Result<(), String> {
        self.ide.open_file_for_test(path)
    }

    #[doc(hidden)]
    pub fn active_ide_cursor_for_test(&self) -> Option<(PathBuf, usize)> {
        self.ide.active_cursor_for_test()
    }

    /// Whether the active IDE editor has unsaved changes. Test-only observability for
    /// input-path regression tests.
    #[doc(hidden)]
    pub fn ide_active_dirty_for_test(&self) -> bool {
        self.ide.active_dirty_for_test()
    }

    /// Gutter mark on one active-editor line; test-only observability.
    #[doc(hidden)]
    pub fn ide_active_gutter_mark_for_test(
        &self,
        line: usize,
    ) -> Option<crate::editor::GutterMark> {
        self.ide.active_gutter_mark_for_test(line)
    }

    fn layout_state(&self) -> ProjectLayoutState {
        let (explorer_width, right_width, bottom_height) = self.ide.sizes();
        ProjectLayoutState {
            mode: self.mode,
            explorer_width,
            right_width,
            bottom_height,
            left_visible: self.left_visible,
            bottom_visible: self.bottom_visible,
            right_visible: self.right_visible,
        }
    }

    fn apply_project_layout_json(&mut self, json: Option<&str>) {
        let layout = json
            .and_then(|json| serde_json::from_str::<ProjectLayoutState>(json).ok())
            .unwrap_or_default();
        self.mode = layout.mode;
        self.left_visible = layout.left_visible;
        self.bottom_visible = layout.bottom_visible;
        self.right_visible = layout.right_visible;
        self.ide.apply_sizes(
            layout.explorer_width,
            layout.right_width,
            layout.bottom_height,
        );
    }

    fn save_project_layout(&mut self) {
        if self.sample_mode {
            return;
        }
        let Some(root) = self.layout_project_root.clone().or_else(|| {
            self.state
                .project
                .as_ref()
                .map(|project| project.root.clone())
        }) else {
            return;
        };
        if let Ok(json) = serde_json::to_string(&self.layout_state())
            && let Some(port) = &mut self.port
        {
            port.save_project_layout(root, json);
        }
    }

    fn sync_project_layout(&mut self) {
        if self.sample_mode {
            return;
        }
        let root = self
            .state
            .project
            .as_ref()
            .map(|project| project.root.clone());
        if root == self.layout_project_root {
            return;
        }
        self.layout_project_root = root.clone();
        if let (Some(root), Some(port)) = (root, &mut self.port) {
            port.load_project_layout(root);
        }
    }

    /// Was "Open folder…" clicked in the project menu since the last `take`?
    pub fn take_open_folder_click(&mut self) -> bool {
        std::mem::take(&mut self.open_folder_clicked)
    }

    /// Was "Attach file…" clicked in the composer since the last `take`?
    pub fn take_attach_click(&mut self) -> bool {
        std::mem::take(&mut self.attach_clicked)
    }

    /// Was the install dialog's "Choose folder…" clicked since the last `take`?
    pub fn take_index_dest_click(&mut self) -> bool {
        std::mem::take(&mut self.index_dest_clicked)
    }

    pub fn index_picker_start(&self) -> Option<PathBuf> {
        self.state
            .index
            .install_dialog
            .as_ref()
            .and_then(|dialog| dialog.dest.clone())
            .or_else(|| {
                self.state
                    .project
                    .as_ref()
                    .and_then(|project| project_drive_tools(&project.root))
            })
    }

    /// The native picker resolved: remember the folder and ask the daemon for a fresh plan.
    pub fn set_index_dest(&mut self, dest: PathBuf) {
        if let Some(dialog) = &mut self.state.index.install_dialog {
            dialog.dest = Some(dest.clone());
            dialog.plan = None;
            dialog.error = None;
            // A new folder re-decides the system-drive question.
            dialog.c_confirmed = false;
        }
        if let Some(port) = &mut self.port {
            port.index_call(forge_core::index::IndexCall::InstallPlan { dest });
        }
    }

    fn apply_index_action(&mut self, action: IndexAction) {
        match action {
            IndexAction::OpenInstall => {
                let suggested = self
                    .state
                    .project
                    .as_ref()
                    .and_then(|project| project_drive_tools(&project.root));
                let dialog = InstallDialog {
                    dest: suggested,
                    ..InstallDialog::default()
                };
                let dest = dialog.dest.clone();
                self.state.index.install_dialog = Some(dialog);
                if let (Some(dest), Some(port)) = (dest, self.port.as_mut()) {
                    port.index_call(forge_core::index::IndexCall::InstallPlan { dest });
                }
            }
            IndexAction::SyncNow | IndexAction::Reindex => {
                if let (Some(project), Some(port)) = (
                    self.state.project.as_ref().map(|project| project.id),
                    self.port.as_mut(),
                ) {
                    port.index_call(forge_core::index::IndexCall::Refresh {
                        project,
                        full: action == IndexAction::Reindex,
                    });
                }
            }
            IndexAction::SetAuto(auto) => {
                if let Some(port) = &mut self.port {
                    port.index_call(forge_core::index::IndexCall::SetAuto { auto });
                }
            }
        }
    }

    fn right_visible_for_width(&self, ctx: &egui::Context) -> bool {
        if self.sample_mode {
            return true;
        }
        self.right_visible
            && ctx.input(|input| input.viewport_rect().width()) >= RIGHT_PANEL_BREAKPOINT
    }

    pub fn show(&mut self, ui: &mut Ui) -> ShellOutput {
        if let Some(pane) = &mut self.browser {
            pane.native_page = None;
        }
        self.drain_port();
        self.switch_for_reveal();
        self.drain_browser_port(ui.ctx());
        self.sync_project_layout();
        self.issue_followups();

        let project_name = self.state.project.as_ref().map(|p| p.name.as_str());
        let branch = self.state.branch.as_deref();
        let agents_running = self.state.running_count();
        let layout_before = (
            self.mode,
            self.left_visible,
            self.bottom_visible,
            self.right_visible,
        );
        let browser_counts = self
            .browser
            .as_ref()
            .map(BrowserPane::tab_counts)
            .unwrap_or((0, 0));
        let mut browser_segment = self
            .browser
            .as_ref()
            .map(|pane| pane.segment)
            .unwrap_or_default();
        let open_id = self.state.project.as_ref().map(|project| project.id);
        let mut recent_projects: Vec<crate::project_menu::RecentProject> = self
            .state
            .recent_projects
            .iter()
            .map(|project| crate::project_menu::RecentProject {
                name: project.name.clone(),
                root: project.root.clone(),
                active: Some(project.id) == open_id,
            })
            .collect();
        // The open project is always listed, even before the list reply arrives.
        if let Some(project) = &self.state.project
            && !recent_projects.iter().any(|row| row.active)
        {
            recent_projects.insert(
                0,
                crate::project_menu::RecentProject {
                    name: project.name.clone(),
                    root: project.root.clone(),
                    active: true,
                },
            );
        }
        let mut input = TitleBarInput {
            app: &mut self.app,
            project_name,
            recent_projects: &recent_projects,
            branch,
            agents_running,
            left_visible: &mut self.left_visible,
            bottom_visible: &mut self.bottom_visible,
            right_visible: &mut self.right_visible,
            mode: &mut self.mode,
            dev_state: self.ide.dev_button_state(),
            browser_open: self.browser.is_some(),
            browser_counts,
            browser_segment: &mut browser_segment,
        };
        let title = title_bar(ui, &self.theme, &mut input);
        if let Some(pane) = &mut self.browser
            && pane.segment != browser_segment
        {
            pane.segment = browser_segment;
            pane.selected = None;
        }
        if title.browser_clicked {
            if self.browser.is_some() {
                self.hide_browser();
            } else if self.sample_mode {
                self.browser = Some(BrowserPane::sample());
            } else {
                let mut pane = self.browser_hidden.take().unwrap_or_default();
                pane.refresh_view();
                pane.project_open = self.state.project.is_some();
                self.browser = Some(pane);
                if let (Some(pane), Some(port), Some(project)) = (
                    self.browser.as_mut(),
                    self.browser_port.as_mut(),
                    self.state.project.as_ref().map(|project| project.id),
                ) && pane.take_view_needed()
                {
                    port.view(project);
                }
            }
        }
        if title.branch_clicked {
            // The branch chip opens source control, in the IDE where that panel lives.
            self.hide_browser();
            self.mode = LayoutMode::Ide;
            self.left_visible = true;
            self.ide.show_source_control();
        }
        if title.dev_clicked
            && self.mode == LayoutMode::Ide
            && !self.sample_mode
            && let Some(port) = &mut self.port
        {
            self.ide.toggle_dev_server(port.as_mut());
        }
        if layout_before
            != (
                self.mode,
                self.left_visible,
                self.bottom_visible,
                self.right_visible,
            )
        {
            self.save_project_layout();
        }
        if crate::project_menu::take_open_folder_click(ui.ctx()) {
            self.open_folder_clicked = true;
        }
        if let Some(root) = crate::project_menu::take_project_pick(ui.ctx()) {
            self.open_project(root);
        }

        let c = self.theme.colors;
        let status_out = Panel::bottom("forge_status_bar")
            .exact_size(self.theme.sizes.status_bar)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(c.panel)
                    .inner_margin(Margin::symmetric(10, 0)),
            )
            .show(ui, |ui| {
                show_status_bar(
                    ui,
                    &self.theme,
                    Some(&self.state),
                    self.sample_mode,
                    self.mode == LayoutMode::Ide,
                    self.sample_index_popup,
                )
            });
        let status = status_out.response.rect;
        if let Some(action) = status_out.inner {
            self.apply_index_action(action);
        }

        let mut sessions_output = SessionsOutput::default();
        let ide_mode = self.app == AppKind::Code && self.mode == LayoutMode::Ide;
        let browser_open = self.browser.is_some();
        let left = (!ide_mode && !browser_open && self.left_visible).then(|| {
            Panel::left("forge_sessions")
                .resizable(false)
                .exact_size(self.theme.sizes.sidebar)
                .show_separator_line(false)
                .frame(Frame::new().fill(c.panel))
                .show(ui, |ui| {
                    sessions_output = show_sessions(
                        ui,
                        &self.theme,
                        &self.state.sessions,
                        self.state.selected,
                        &mut self.filter,
                        self.state.project.is_some(),
                        &mut self.state.session_ui,
                        &self.state.engines,
                    );
                })
                .response
                .rect
        });
        let mut heads_actions = Vec::new();
        let show_right = !ide_mode && !browser_open && self.right_visible_for_width(ui.ctx());
        // Hidden screenshots run on a scaled, invisible window where egui's right panel can be
        // placed outside the captured surface. Sample mode therefore draws the same panel in a
        // clipped child ui below; the real app keeps the native panel path.
        let right = (show_right && !self.sample_mode).then(|| {
            Panel::right("forge_heads")
                .resizable(false)
                .exact_size(self.theme.sizes.right_panel)
                .show_separator_line(false)
                .frame(Frame::new().fill(c.panel))
                .show(ui, |ui| {
                    heads_actions = show_heads_panel(ui, &self.theme, &mut self.state);
                })
                .response
                .rect
        });
        let center = CentralPanel::no_frame()
            .frame(Frame::new().fill(c.bg))
            .show(ui, |ui| {
                if show_right && self.sample_mode {
                    let max = ui.max_rect();
                    let width = (max.width() - self.theme.sizes.right_panel).max(320.0);
                    let rect = egui::Rect::from_min_max(
                        max.min,
                        egui::pos2(max.left() + width, max.bottom()),
                    );
                    let mut center_ui =
                        ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(*ui.layout()));
                    center_ui.shrink_clip_rect(rect);
                    self.center_panel(&mut center_ui);
                } else {
                    self.center_panel(ui);
                }
            })
            .response
            .rect;
        let right = if show_right && self.sample_mode {
            let width = self
                .theme
                .sizes
                .right_panel
                .min((center.width() - 320.0).max(0.0));
            let rect = egui::Rect::from_min_max(
                egui::pos2(center.right() - width, center.top()),
                egui::pos2(center.right(), status.top()),
            );
            ui.painter().rect_filled(rect, 0.0, c.panel);
            ui.painter()
                .vline(rect.left(), rect.y_range(), Stroke::new(1.0, c.border));
            let mut heads_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            heads_ui.shrink_clip_rect(rect);
            heads_actions = show_heads_panel(&mut heads_ui, &self.theme, &mut self.state);
            Some(rect)
        } else {
            right
        };
        self.apply_heads_actions(heads_actions);

        ui.painter().hline(
            status.x_range(),
            status.top() + 0.5,
            Stroke::new(1.0, c.border),
        );
        if let Some(rect) = left {
            ui.painter().vline(
                rect.right() - 0.5,
                rect.y_range(),
                Stroke::new(1.0, c.border),
            );
        }
        if let Some(rect) = right {
            ui.painter().vline(
                rect.left() + 0.5,
                rect.y_range(),
                Stroke::new(1.0, c.border),
            );
        }

        self.dialogs(ui);
        self.apply_sessions_output(sessions_output);
        if self.mode == LayoutMode::Ide
            && !self.sample_mode
            && let Some(action) = self
                .ide
                .show_dev_prompt(ui.ctx(), &self.theme, title.dev_button)
            && let Ok(command) = action
            && let Some(port) = &mut self.port
        {
            self.ide.start_dev_command(command, port.as_mut());
        }

        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        crate::chrome::handle_resize(ui, ui.ctx().input(|i| i.viewport_rect()), maximized);

        ShellOutput {
            title_bar: title,
            app: self.app,
            left,
            center,
            right,
            status_bar: status,
        }
    }

    fn drain_browser_port(&mut self, ctx: &egui::Context) {
        if self.sample_mode {
            return;
        }
        let mut events = Vec::new();
        if let Some(port) = &mut self.browser_port {
            events = port.drain_events(Duration::from_millis(2));
        }
        if events.is_empty() {
            return;
        }
        if let Some(pane) = &mut self.browser
            && pane.apply_events(events)
        {
            // One repaint for the whole drained batch; no frames means no repaint at all.
            ctx.request_repaint();
        }
    }

    /// Close the browser view, keeping its state for the next open.
    fn hide_browser(&mut self) {
        if let (Some(pane), Some(port)) = (self.browser.as_mut(), self.browser_port.as_mut())
            && let Some(tab) = pane.subscribed_tab.take()
        {
            port.unsubscribe(tab);
        }
        if let Some(pane) = self.browser.take() {
            self.browser_hidden = Some(pane);
        }
    }

    fn apply_browser_output(&mut self, output: BrowserOutput) {
        for action in output.actions {
            match action {
                BrowserAction::Control { tab, cmd } => {
                    if let Some(port) = &mut self.browser_port {
                        port.control(tab, cmd);
                    }
                }
                BrowserAction::Steer { session, text } => {
                    if let Some(port) = &mut self.browser_port {
                        port.steer(session, text);
                    }
                }
                BrowserAction::OpenUserTab => {
                    match (
                        self.browser_port.as_mut(),
                        self.state.project.as_ref().map(|project| project.id),
                    ) {
                        (Some(port), Some(project)) => {
                            port.open_user_tab(project, None);
                        }
                        (port, project) => {
                            let why = if project.is_none() {
                                "Couldn't open a tab: open a project first."
                            } else if port.is_none() {
                                "Couldn't open a tab: not connected to the Forge daemon."
                            } else {
                                "Couldn't open a tab."
                            };
                            tracing::warn!(why, "browser + did nothing");
                            if let Some(pane) = &mut self.browser {
                                pane.blocked_notice = Some(why.to_owned());
                                pane.opening_tab = false;
                            }
                        }
                    }
                }
                BrowserAction::CloseTab { tab } => {
                    if let Some(port) = &mut self.browser_port {
                        port.close_tab(tab);
                    }
                }
                BrowserAction::Navigate { tab, url } => {
                    if let Some(port) = &mut self.browser_port {
                        port.navigate(tab, url);
                    }
                }
                BrowserAction::SetDevice { tab, preset } => {
                    if let Some(port) = &mut self.browser_port {
                        port.set_device(tab, preset);
                    }
                }
                BrowserAction::Subscribe { tab, hint } => {
                    if let Some(port) = &mut self.browser_port {
                        port.subscribe(tab, hint);
                    }
                }
                BrowserAction::Unsubscribe { tab } => {
                    if let Some(port) = &mut self.browser_port {
                        port.unsubscribe(tab);
                    }
                }
                BrowserAction::Still { tab } => {
                    if let Some(port) = &mut self.browser_port {
                        port.still(tab);
                    }
                }
                BrowserAction::History { tab, step } => {
                    if let Some(port) = &mut self.browser_port {
                        port.history(tab, step);
                    }
                }
            }
        }
    }

    fn switch_for_reveal(&mut self) {
        if self.state.pending_reveal.is_none() {
            return;
        }
        if self.app == AppKind::Code {
            self.hide_browser();
            self.mode = LayoutMode::Ide;
            self.left_visible = true;
        } else {
            self.state.pending_reveal = None;
        }
    }

    fn drain_port(&mut self) {
        if self.sample_mode {
            return;
        }
        let mut events = Vec::new();
        if let Some(port) = &mut self.port {
            events = port.drain_events(Duration::from_millis(2));
        }
        for event in events {
            if let PortEvent::Command {
                result: Ok(crate::agent::PortOutcome::ProjectLayoutLoaded { root, json }),
                ..
            } = &event
                && Some(root) == self.layout_project_root.as_ref()
            {
                self.apply_project_layout_json(json.as_deref());
            }
            let mut draft_session = None;
            if let PortEvent::Command { id, result, .. } = &event
                && self.draft.creating == Some(*id)
            {
                self.draft.creating = None;
                if let Ok(crate::agent::PortOutcome::SessionCreated { session }) = result {
                    draft_session = Some(session.session.id);
                }
            }
            self.state.apply(&event);
            if let Some(session) = draft_session {
                self.send_draft_to(session);
            }
            if let Some(port) = &mut self.port {
                self.ide.apply_port_event(&event, port.as_mut());
            }
        }
    }

    fn issue_followups(&mut self) {
        if self.sample_mode {
            return;
        }
        if let (Some(pane), Some(port), Some(project)) = (
            self.browser.as_mut(),
            self.browser_port.as_mut(),
            self.state.project.as_ref().map(|project| project.id),
        ) && pane.take_view_needed()
        {
            port.view(project);
        }
        if let Some(port) = &mut self.port {
            // Startup, once: the link thread reads the kv and the outcome opens the project.
            if !self.state.last_project_requested {
                port.load_last_project();
                self.state.last_project_requested = true;
            }
            // The project menu's recent list: at startup and again after each project opens.
            if !self.state.projects_requested {
                port.list_projects();
                self.state.projects_requested = true;
            }
            if let Some(root) = self.state.pending_open_root.take() {
                port.open_project(root);
            }
            if self.state.sessions_stale
                && let Some(project) = &self.state.project
            {
                port.list_sessions(project.id);
                self.state.sessions_stale = false;
            }
            if !self.state.engines_requested && self.state.project.is_some() {
                port.engines();
                self.state.engines_requested = true;
            }
            if let Some(session) = self.state.selected
                && self.state.transcript_needs_load(session)
            {
                let command = port.load_transcript(session);
                self.state.track_transcript_load(command, session);
            }
            if self.state.project.is_some()
                && matches!(
                    self.state.connection,
                    crate::agent::port::PortConnection::Connected { .. }
                )
                && !self.state.index.status_requested
            {
                port.index_call(forge_core::index::IndexCall::Status);
                self.state.index.status_requested = true;
            }
            if let Some(session) = self.state.selected {
                let pair_on = self
                    .state
                    .sessions
                    .iter()
                    .find(|row| row.session.id == session)
                    .and_then(|row| row.settings.pair.as_ref())
                    .is_some();
                if pair_on && self.state.heads_requested.insert(session) {
                    port.head_call(session, forge_core::hydra::HeadCall::List);
                }
            }
            if let Some((session, plan_turn)) = self.pending_approve.take() {
                let settings = self
                    .state
                    .sessions
                    .iter()
                    .find(|row| row.session.id == session)
                    .map(|row| row.settings.clone())
                    .unwrap_or_default();
                let mut build = settings.clone();
                build.mode = AgentMode::Build;
                let start = crate::agent::state::build_start_turn(
                    session,
                    "Build the approved plan.".to_owned(),
                    &build,
                    Vec::new(),
                    Some(plan_turn),
                );
                port.start_turn(start);
                let ui_state = self.state.ui_for(session);
                ui_state.plan_waiting = None;
            }
        }
    }

    fn apply_sessions_output(&mut self, output: SessionsOutput) {
        if let Some(id) = output.select {
            self.state.selected = Some(id);
        }
        let menu = output.menu;
        if let Some(id) = menu.delete {
            self.state.delete_dialog = Some(id);
        }
        if let Some(id) = menu.rename {
            let title = self
                .state
                .sessions
                .iter()
                .find(|row| row.session.id == id)
                .map(|row| row.session.title.clone())
                .unwrap_or_default();
            self.state.ui_for(id).rename = Some(title);
        }
        if let Some(id) = output.rename_cancel {
            self.state.ui_for(id).rename = None;
        }
        if let Some((id, title)) = output.rename_commit {
            self.state.ui_for(id).rename = None;
            if let Some(port) = &mut self.port {
                port.update_session(
                    id,
                    SessionPatch {
                        title: Some(title),
                        settings: None,
                    },
                );
            }
        }
        let patch_settings =
            |shell: &mut Self, id, change: &dyn Fn(&mut forge_core::agent::SessionSettings)| {
                if let Some(row) = shell
                    .state
                    .sessions
                    .iter()
                    .find(|row| row.session.id == id)
                    .cloned()
                    && let Some(port) = &mut shell.port
                {
                    let mut settings = row.settings.clone();
                    change(&mut settings);
                    port.update_session(
                        id,
                        SessionPatch {
                            title: None,
                            settings: Some(settings),
                        },
                    );
                }
            };
        if let Some((id, seconds)) = menu.idle_timeout {
            patch_settings(self, id, &move |settings| {
                settings.idle_timeout_s = Some(seconds)
            });
        }
        if let Some((id, model)) = menu.ask_model {
            patch_settings(self, id, &move |settings| {
                settings.ask_model = model.clone()
            });
        }
        if output.new_session {
            self.new_session_or_open_folder();
        }
    }

    fn apply_ide_output(&mut self, output: crate::ide::IdeOutput) {
        self.apply_heads_actions(output.right.heads_actions.clone());
        for action in output.actions {
            match action {
                IdeAction::OpenFile(_) => {
                    // The IDE opened the file before reporting it.
                }
                IdeAction::OpenFolder => self.open_folder_clicked = true,
                IdeAction::SwitchToAgentic => {
                    self.mode = LayoutMode::Agentic;
                    self.save_project_layout();
                }
                IdeAction::ShowLeftPanel => {
                    self.left_visible = true;
                    self.save_project_layout();
                }
            }
        }
        if let Some((session, composer)) = output.right.composer {
            self.apply_composer_output(session, composer);
        }
        if let Some((session, turn)) = output.right.approve_plan {
            self.pending_approve = Some((session, turn));
        }
        if let Some((session, checkpoint)) = output.right.rewind {
            self.state.rewind_dialog = Some((session, checkpoint));
        }
        if output.right.new_session {
            self.new_session_or_open_folder();
        }
        if output.layout_dirty {
            self.layout_was_resizing = true;
        }
        if self.layout_was_resizing && !output.layout_resizing {
            self.layout_was_resizing = false;
            self.save_project_layout();
        }
    }

    fn dialogs(&mut self, ui: &mut Ui) {
        if let Some((session, checkpoint)) = self.state.rewind_dialog {
            match popups::rewind_dialog(ui, &self.theme, checkpoint) {
                DialogChoice::Confirmed => {
                    if let Some(port) = &mut self.port {
                        port.rewind(session, checkpoint);
                    }
                    self.state.rewind_dialog = None;
                }
                DialogChoice::Cancelled => self.state.rewind_dialog = None,
                DialogChoice::Pending => {}
            }
        }
        if self.state.index.install_dialog.is_some() {
            let action = {
                let dialog = self.state.index.install_dialog.as_mut();
                match dialog {
                    Some(dialog) => show_install_dialog(ui, &self.theme, dialog),
                    None => InstallAction::Pending,
                }
            };
            match action {
                InstallAction::Pending => {}
                InstallAction::PickFolder => self.index_dest_clicked = true,
                InstallAction::Cancel => self.state.index.install_dialog = None,
                InstallAction::Install {
                    dest,
                    version,
                    c_confirmed,
                } => {
                    if let Some(port) = &mut self.port {
                        port.index_call(forge_core::index::IndexCall::Install {
                            dest,
                            version,
                            c_confirmed,
                        });
                        self.state.index.installing = true;
                        if let Some(dialog) = &mut self.state.index.install_dialog {
                            dialog.installing = true;
                            dialog.error = None;
                        }
                    }
                }
            }
        }
        if let Some(session) = self.state.delete_dialog {
            let title = self
                .state
                .sessions
                .iter()
                .find(|row| row.session.id == session)
                .map(|row| row.session.title.clone())
                .unwrap_or_default();
            match popups::delete_dialog(ui, &self.theme, &title) {
                DialogChoice::Confirmed => {
                    if let Some(port) = &mut self.port {
                        port.delete_session(session);
                    }
                    self.state.delete_dialog = None;
                }
                DialogChoice::Cancelled => self.state.delete_dialog = None,
                DialogChoice::Pending => {}
            }
        }
    }

    fn center_panel(&mut self, ui: &mut Ui) {
        let c = self.theme.colors;
        let top = ui.cursor().top();
        ui.painter().hline(
            ui.available_rect_before_wrap().x_range(),
            top + 0.5,
            Stroke::new(1.0, c.border),
        );

        if self.browser.is_some() {
            let theme = self.theme;
            let project_open = self.sample_mode || self.state.project.is_some();
            let output = match self.browser.as_mut() {
                Some(pane) => {
                    pane.project_open = project_open;
                    pane.native_covered = self.native_covered;
                    pane.native_problem.clone_from(&self.native_problem);
                    show_browser(ui, &theme, pane)
                }
                None => BrowserOutput::default(),
            };
            self.apply_browser_output(output);
            return;
        }

        if self.mode == LayoutMode::Ide {
            let project = self.state.project.clone();
            let project_root = project.as_ref().map(|project| project.root.clone());
            let project_name = project.as_ref().map(|project| project.name.as_str());
            let right_visible = self.right_visible_for_width(ui.ctx());
            let output = self.ide.show(
                ui,
                &self.theme,
                &mut self.state,
                IdeProject {
                    root: project_root.as_deref(),
                    name: project_name,
                    sample_mode: self.sample_mode,
                },
                PanelVisibility {
                    left: self.left_visible,
                    bottom: self.bottom_visible,
                    right: right_visible,
                },
                self.port.as_deref_mut(),
            );
            if let Some(reveal) = self.state.pending_reveal.take() {
                self.ide.reveal(&reveal.path, reveal.line);
                ui.ctx().request_repaint();
            }
            self.apply_ide_output(output);
            return;
        }

        if self.state.project.is_none() {
            if empty_state(
                ui,
                &self.theme,
                copy::EMPTY_CODE,
                "Sessions live in a project.",
                Some(copy::MENU_OPEN_FOLDER),
            ) {
                self.open_folder_clicked = true;
            }
            return;
        }
        if self.state.project.is_some()
            && !self.state.engines.is_empty()
            && !self.state.any_engine_installed()
        {
            empty_state(
                ui,
                &self.theme,
                "No agent CLI found.",
                "Install Claude Code, Codex, opencode or Cursor, then reopen Forge.",
                None,
            );
            return;
        }
        let Some(session_id) = self.state.selected else {
            self.draft_center(ui);
            return;
        };

        // Header: title · engine/model chip · checkpoint rewind right.
        let row = self
            .state
            .sessions
            .iter()
            .find(|row| row.session.id == session_id)
            .cloned();
        if let Some(row) = &row {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(18.0);
                ui.label(
                    RichText::new(&row.session.title)
                        .font(font_semibold(theme_text(self, 14.0)))
                        .color(c.text),
                );
                // Canvas: a pair session shows the pair chips only; a solo one its engine.
                if row.settings.pair.is_none() {
                    let chip =
                        crate::composer::engine_chip_label(&row.settings, &self.state.engines);
                    Frame::new()
                        .fill(c.surface)
                        .stroke(Stroke::new(1.0, c.border_strong))
                        .corner_radius(CornerRadius::same(self.theme.radii.r6))
                        .inner_margin(Margin::symmetric(8, 2))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(chip)
                                    .font(font_regular(self.theme.text.chip))
                                    .color(c.text_2),
                            );
                        });
                }
                if let Some(pair) = row
                    .settings
                    .pair
                    .as_ref()
                    .and_then(forge_core::hydra::builtin_recipe)
                {
                    for text in [pair.label.clone(), "own worktree".to_owned()] {
                        Frame::new()
                            .fill(c.surface)
                            .stroke(Stroke::new(1.0, c.border_strong))
                            .corner_radius(CornerRadius::same(self.theme.radii.r6))
                            .inner_margin(Margin::symmetric(8, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(text)
                                        .font(font_regular(self.theme.text.chip))
                                        .color(c.text_2),
                                );
                            });
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(18.0);
                    if let Some(checkpoint) = row.checkpoint {
                        let rewind = ui.add(
                            egui::Button::new(
                                RichText::new("Rewind")
                                    .font(font_regular(self.theme.text.meta))
                                    .color(c.text_muted),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE),
                        );
                        crate::drive::AgentControl::button(
                            format!("session.header.rewind:{checkpoint}"),
                            "Rewind",
                        )
                        .attach(ui, &rewind);
                        if rewind.clicked() {
                            self.state.rewind_dialog = Some((session_id, checkpoint));
                        }
                        ui.label(
                            RichText::new(format!("Checkpoint {checkpoint} ·"))
                                .font(font_regular(self.theme.text.meta))
                                .color(c.text_muted),
                        );
                    } else if self.state.no_checkpoints {
                        ui.label(
                            RichText::new("No checkpoints — not a git repository")
                                .font(font_regular(self.theme.text.meta))
                                .color(c.text_disabled),
                        );
                    }
                });
            });
            ui.add_space(4.0);
        }

        // A head diff replaces the centre pane while open. It is read-only and closes back
        // to the transcript; the head card remains visible in the right panel.
        if self.state.diff_view.is_some() {
            let rect = egui::Rect::from_min_max(ui.cursor().min, ui.max_rect().max);
            let mut diff_ui =
                ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(*ui.layout()));
            let mut close = false;
            if let Some(view) = self.state.diff_view.as_mut() {
                close = show_diff_view(&mut diff_ui, &self.theme, view);
            }
            if close {
                self.state.diff_view = None;
            }
            return;
        }

        let composer_height = 128.0;
        let transcript_rect = egui::Rect::from_min_max(
            ui.cursor().min,
            egui::pos2(
                ui.max_rect().right(),
                ui.max_rect().bottom() - composer_height,
            ),
        );
        let mut transcript_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(transcript_rect)
                .layout(*ui.layout()),
        );
        let mut approve = None;
        let mut rewind_request = None;
        if let Some(session_ui) = self.state.selected_ui() {
            if session_ui.model.blocks().is_empty() {
                let rect = transcript_ui.max_rect();
                transcript_ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "What should we work on?",
                    font_regular(self.theme.text.page_title),
                    c.text_muted,
                );
            } else {
                let out = show_transcript(
                    &mut transcript_ui,
                    &mut session_ui.model,
                    &mut session_ui.list,
                    &self.theme,
                );
                for action in out.actions {
                    match action {
                        TranscriptAction::Rewind { checkpoint } => {
                            rewind_request = Some(checkpoint);
                        }
                        TranscriptAction::ApprovePlan { turn } => approve = Some(turn),
                    }
                }
            }
        }
        if let Some(checkpoint) = rewind_request {
            self.state.rewind_dialog = Some((session_id, checkpoint));
        }
        if let Some(turn) = approve {
            self.pending_approve = Some((session_id, turn));
        }

        let composer_rect = egui::Rect::from_min_max(
            egui::pos2(
                ui.max_rect().left(),
                ui.max_rect().bottom() - composer_height,
            ),
            ui.max_rect().max,
        );
        let mut composer_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(composer_rect)
                .layout(*ui.layout()),
        );
        composer_ui.add_space(6.0);
        let row = row.unwrap_or_else(|| {
            let now = now_ms();
            forge_core::agent::SessionRow {
                session: forge_core::Session {
                    id: session_id,
                    project: forge_core::ProjectId(0),
                    title: String::new(),
                    created_at_ms: now,
                },
                status: SessionStatus::Idle,
                last_active_ms: now,
                checkpoint: None,
                settings: forge_core::agent::SessionSettings::default(),
            }
        });
        let focus = self.state.focus_composer;
        self.state.focus_composer = false;
        let engines = self.state.engines.clone();
        let any_installed = self.state.any_engine_installed() || engines.is_empty();
        let heads = self.state.heads.get(&session_id).cloned();
        let mut output = ComposerOutput::default();
        let model_updates = self.state.model_updates;
        let lists = self.state.agent_lists.clone();
        if let Some(session_ui) = self.state.selected_ui() {
            output = show_composer(
                &mut composer_ui,
                &self.theme,
                &row,
                session_ui,
                &engines,
                model_updates,
                &lists,
                any_installed,
                focus,
                heads.as_ref(),
            );
        }
        self.apply_composer_output(session_id, output);
    }

    /// "+", "New session" and "Start a session": with a project, create a session; without
    /// one, open the folder picker (sessions live in a project), never a dead button.
    fn new_session_or_open_folder(&mut self) {
        match (&mut self.port, &self.state.project) {
            (Some(port), Some(project)) => {
                port.create_session(project.id);
            }
            (_, None) => self.open_folder_clicked = true,
            (None, Some(_)) => {}
        }
    }

    /// A project is open and no session is selected: the canvas composer is still there, and
    /// the first Send creates the session and sends the draft into it.
    fn draft_center(&mut self, ui: &mut Ui) {
        let c = self.theme.colors;
        let composer_height = 128.0;
        let max = ui.max_rect();
        let prompt_rect = egui::Rect::from_min_max(
            egui::pos2(max.left(), ui.cursor().top()),
            egui::pos2(max.right(), max.bottom() - composer_height),
        );
        ui.painter().text(
            prompt_rect.center(),
            egui::Align2::CENTER_CENTER,
            "What should we work on?",
            font_regular(self.theme.text.page_title),
            c.text_muted,
        );
        let composer_rect = egui::Rect::from_min_max(
            egui::pos2(max.left(), max.bottom() - composer_height),
            max.max,
        );
        let mut composer_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(composer_rect)
                .layout(*ui.layout()),
        );
        composer_ui.add_space(6.0);
        let now = now_ms();
        let row = forge_core::agent::SessionRow {
            session: forge_core::Session {
                id: SessionId(0),
                project: self
                    .state
                    .project
                    .as_ref()
                    .map(|project| project.id)
                    .unwrap_or(forge_core::ProjectId(0)),
                title: String::new(),
                created_at_ms: now,
            },
            status: SessionStatus::Idle,
            last_active_ms: now,
            checkpoint: None,
            settings: self.draft.settings.clone(),
        };
        let focus = std::mem::take(&mut self.state.focus_composer);
        let engines = self.state.engines.clone();
        let any_installed = self.state.any_engine_installed() || engines.is_empty();
        self.draft.ui.sending = self.draft.creating.is_some();
        let output = show_composer(
            &mut composer_ui,
            &self.theme,
            &row,
            &mut self.draft.ui,
            &engines,
            self.state.model_updates,
            &self.state.agent_lists,
            any_installed,
            focus,
            None,
        );
        // The session menu (rename, delete, …) has no session to act on yet: ignored.
        if let Some(on) = output.model_updates {
            self.set_model_updates(on);
        }
        self.agent_requests(&output.agent_requests);
        if let Some(path) = output.remove_attachment {
            self.draft.ui.attachments.retain(|p| p != &path);
        }
        if output.attach_file {
            self.attach_clicked = true;
        }
        if output.settings_changed
            && let Some(settings) = output.settings
        {
            self.draft.settings = settings;
        }
        if output.send
            && self.draft.creating.is_none()
            && !self.draft.ui.draft.trim().is_empty()
            && let Some(port) = &mut self.port
            && let Some(project) = &self.state.project
        {
            self.draft.creating = Some(port.create_session(project.id));
        }
    }

    /// The session created for the draft exists: move the draft into it and send.
    fn send_draft_to(&mut self, session: SessionId) {
        let draft = std::mem::take(&mut self.draft);
        if let Some(row) = self
            .state
            .sessions
            .iter_mut()
            .find(|row| row.session.id == session)
        {
            row.settings = draft.settings.clone();
        }
        if let Some(port) = &mut self.port {
            port.update_session(
                session,
                SessionPatch {
                    title: None,
                    settings: Some(draft.settings),
                },
            );
        }
        let target = self.state.ui_for(session);
        target.draft = draft.ui.draft;
        target.attachments = draft.ui.attachments;
        self.apply_composer_output(
            session,
            ComposerOutput {
                send: true,
                ..ComposerOutput::default()
            },
        );
    }

    fn apply_heads_actions(&mut self, actions: Vec<HeadsAction>) {
        for action in actions {
            let lead = match &action {
                HeadsAction::Interrupt { lead, .. }
                | HeadsAction::Send { lead, .. }
                | HeadsAction::Diff { lead, .. }
                | HeadsAction::Open { lead, .. }
                | HeadsAction::Close { lead, .. } => *lead,
            };
            if let Some(call) = head_action_call(&action)
                && let Some(port) = &mut self.port
            {
                port.head_call(lead, call);
            }
        }
    }

    /// The picker's "Update model lists" switch: show the new state at once and tell the
    /// daemon, which answers with the refreshed lists.
    fn set_model_updates(&mut self, on: bool) {
        self.state.model_updates = on;
        if let Some(port) = &mut self.port {
            port.set_model_updates(on);
        }
    }

    fn agent_requests(&mut self, requests: &[crate::composer::AgentRequest]) {
        let Some(port) = &mut self.port else {
            return;
        };
        let project = self.state.project.as_ref().map(|project| project.id);
        for request in requests {
            match request {
                crate::composer::AgentRequest::ReadOptions(agent) => {
                    let command = port.read_agent_options(agent.clone(), project);
                    self.state.agent_lists.track_read(command, agent.clone());
                }
                crate::composer::AgentRequest::Add(agent) => {
                    port.add_agent(agent.clone());
                }
                crate::composer::AgentRequest::Remove(agent) => {
                    port.remove_agent(agent.clone());
                }
            }
        }
    }

    fn apply_composer_output(&mut self, session_id: SessionId, output: ComposerOutput) {
        if let Some(on) = output.model_updates {
            self.set_model_updates(on);
        }
        self.agent_requests(&output.agent_requests);
        if output.menu != crate::sessions::SessionMenuOutput::default() {
            self.apply_sessions_output(SessionsOutput {
                menu: output.menu.clone(),
                ..SessionsOutput::default()
            });
        }
        if let Some(path) = output.remove_attachment
            && let Some(ui_state) = self.state.selected_ui()
        {
            ui_state.attachments.retain(|p| p != &path);
        }
        if output.attach_file {
            // The shell cannot open a native picker; the app owns it and reports the
            // choice back through `attach_file`.
            self.attach_clicked = true;
        }
        if let (true, Some(settings)) = (output.settings_changed, output.settings.clone()) {
            if let Some(port) = &mut self.port {
                port.update_session(
                    session_id,
                    SessionPatch {
                        title: None,
                        settings: Some(settings.clone()),
                    },
                );
            }
            // Optimistic update so the composer reflects the choice at once.
            if let Some(row) = self
                .state
                .sessions
                .iter_mut()
                .find(|row| row.session.id == session_id)
            {
                row.settings = settings;
            }
        }
        if output.stop_all {
            let head_ids = self
                .state
                .heads
                .get(&session_id)
                .map(|model| model.running_ids())
                .unwrap_or_default();
            if let Some(port) = &mut self.port {
                for head in head_ids {
                    port.head_call(session_id, forge_core::hydra::HeadCall::Interrupt { head });
                }
            }
        }
        if output.stop || output.stop_all {
            let turn = self
                .state
                .session_ui
                .get(&session_id)
                .and_then(|ui_state| ui_state.running_turn);
            if let (Some(port), Some(turn)) = (&mut self.port, turn) {
                port.interrupt_turn(turn);
            }
        }
        if output.send {
            // The draft and attachments stay in the composer until TurnStarted: a failed
            // start loses nothing, and the sending flag disables Send for the wait.
            let (prompt, attachments) = match self.state.session_ui.get(&session_id) {
                Some(ui_state) => {
                    let prompt = ui_state.draft.trim().to_owned();
                    if prompt.is_empty() {
                        return;
                    }
                    (prompt, ui_state.attachments.clone())
                }
                None => return,
            };
            let settings = self
                .state
                .sessions
                .iter()
                .find(|row| row.session.id == session_id)
                .map(|row| row.settings.clone())
                .unwrap_or_default();
            let start = crate::agent::state::build_start_turn(
                session_id,
                prompt,
                &settings,
                attachments,
                None,
            );
            if let Some(port) = &mut self.port {
                let command = port.start_turn(start);
                self.state.track_send(command, session_id);
            }
        }
    }

    /// Attach a file chosen in the native picker to the selected session's draft.
    pub fn attach_file(&mut self, path: PathBuf) {
        if let Some(id) = self.state.selected {
            self.state.ui_for(id).attachments.push(path);
        } else {
            self.draft.ui.attachments.push(path);
        }
    }
}

fn theme_text(shell: &Shell, size: f32) -> f32 {
    let _ = shell;
    size
}

/// A centred empty state. With `action`, a primary button under the text; returns whether it
/// was clicked.
fn empty_state(ui: &mut Ui, theme: &Theme, title: &str, body: &str, action: Option<&str>) -> bool {
    let c = theme.colors;
    let mut clicked = false;
    ui.add_space(ui.available_height() / 3.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(title)
                .font(font_medium(theme.text.page_title))
                .color(c.text_muted),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new(body)
                .font(font_regular(theme.text.dense))
                .color(c.text_disabled),
        );
        if let Some(label) = action {
            ui.add_space(theme.space.s12);
            let button = ui
                .add(primary_button(theme, label))
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            crate::drive::AgentControl::button("empty.action", label).attach(ui, &button);
            clicked = button.clicked();
        }
    });
    clicked
}

/// The canvas `.btn.pri` button: light fill, dark text, 30 px tall.
pub(crate) fn primary_button<'a>(theme: &Theme, label: &str) -> egui::Button<'a> {
    let c = theme.colors;
    egui::Button::new(
        RichText::new(label)
            .font(font_medium(theme.text.dense))
            .color(c.primary_text),
    )
    .fill(c.primary_bg)
    .stroke(Stroke::new(1.0, c.primary_bg))
    .corner_radius(CornerRadius::same(theme.radii.r8))
    .min_size(egui::vec2(120.0, 30.0))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[cfg(windows)]
    #[test]
    fn project_drive_tools_suggests_the_project_drive() {
        assert_eq!(
            project_drive_tools(Path::new(r"G:\work\app")),
            Some(PathBuf::from(r"G:\ForgeTools"))
        );
        assert_eq!(project_drive_tools(Path::new(r"\\server\share\app")), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn project_drive_tools_has_no_default_without_drive_letters() {
        assert_eq!(project_drive_tools(Path::new("/Users/a/app")), None);
    }
}
