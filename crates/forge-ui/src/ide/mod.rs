//! IDE mode: activity bar, Explorer, editor slot, bottom panel and Agent | Heads panel.

pub mod activity;
pub mod agent_id;
pub mod bottom;
pub mod dev;
mod editor_watch;
pub mod explorer;
pub mod paint;
pub mod right;
pub mod scm;
pub mod terminal_view;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use egui::{CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, vec2};
use forge_core::ipc_repo::{RepoBlobRef, RepoOutcome, RepoRequest};
use forge_core::{ProjectId, SessionId};
use serde::{Deserialize, Serialize};

use activity::{ActivityAction, ActivityItem, show_activity_bar};
use bottom::{BottomTab, show_bottom_panel};
use editor_watch::{EditorWatchCommand, EditorWatchUpdate, EditorWatchWorker};
use explorer::badges::badges_from_repo_entries;
use explorer::{Explorer, ExplorerAction};
use right::{RightPanelOutput, RightTab, show_right_panel};
use scm::ScmPanel;
use terminal_view::TerminalView;

use crate::agent::AgentPort;
use crate::agent::state::AgentState;
use crate::drive::{AgentControl, view_only};
use crate::editor::{Editor, ReadOnlyReason, SaveMode, SaveOutcome, Tabs};
use crate::theme::Theme;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutMode {
    /// The sessions/transcript layout.
    #[default]
    Agentic,
    Ide,
}

/// Per-project layout state persisted in the store kv.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectLayoutState {
    pub mode: LayoutMode,
    pub explorer_width: f32,
    pub right_width: f32,
    pub bottom_height: f32,
    pub left_visible: bool,
    pub bottom_visible: bool,
    pub right_visible: bool,
}

impl Default for ProjectLayoutState {
    fn default() -> Self {
        let theme = Theme::forge_dark();
        Self {
            mode: LayoutMode::Agentic,
            explorer_width: theme.sizes.explorer,
            right_width: theme.sizes.ide_right_panel,
            bottom_height: theme.sizes.bottom_panel,
            left_visible: true,
            bottom_visible: true,
            right_visible: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdeAction {
    OpenFile(PathBuf),
    OpenFolder,
    SwitchToAgentic,
    /// An activity item was picked while the side panel was hidden: show it.
    ShowLeftPanel,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct IdeProject<'a> {
    pub root: Option<&'a Path>,
    pub name: Option<&'a str>,
    pub sample_mode: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PanelVisibility {
    pub left: bool,
    pub bottom: bool,
    pub right: bool,
}

#[derive(Debug, Default)]
pub struct IdeOutput {
    pub actions: Vec<IdeAction>,
    pub right: RightPanelOutput,
    pub layout_dirty: bool,
    pub layout_resizing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AgentTurnBases {
    session: SessionId,
    before: u32,
    after: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct GutterBaseRequest {
    head_requested: bool,
    turn_bases: Option<AgentTurnBases>,
}

/// IDE layout state. The editor tabs own open document buffers; the Explorer owns file rows.
pub struct IdeLayout {
    pub explorer: Explorer,
    pub right_tab: RightTab,
    pub bottom_tab: BottomTab,
    pub terminal: TerminalView,
    pub scm: ScmPanel,
    activity: ActivityItem,
    pub explorer_width: f32,
    pub right_width: f32,
    pub bottom_height: f32,
    tabs: Tabs,
    editor_error: Option<String>,
    save_conflict: BTreeSet<PathBuf>,
    close_confirm: Option<usize>,
    project_root: Option<PathBuf>,
    gutter_bases: HashMap<PathBuf, GutterBaseRequest>,
    editor_watch: Option<EditorWatchWorker>,
    editor_watch_rx: Option<std::sync::mpsc::Receiver<EditorWatchUpdate>>,
    editor_watch_generation: u64,
    editor_watch_files: Vec<(PathBuf, Option<u64>)>,
    sample_loaded: bool,
}

fn consume_save_shortcut(ui: &mut Ui) -> bool {
    ui.input_mut(|input| {
        input.consume_key(egui::Modifiers::COMMAND, egui::Key::S)
            || (!cfg!(target_os = "macos")
                && input.consume_key(egui::Modifiers::CTRL, egui::Key::S))
    })
}

impl IdeLayout {
    /// Show the source-control panel. Used by the screenshot harness and by the activity bar.
    pub fn show_source_control(&mut self) {
        self.activity = ActivityItem::SourceControl;
    }

    pub fn new(theme: &Theme) -> Self {
        Self {
            explorer: Explorer::default(),
            right_tab: RightTab::Agent,
            bottom_tab: BottomTab::Terminal,
            terminal: TerminalView::new(),
            scm: ScmPanel::default(),
            activity: ActivityItem::Explorer,
            explorer_width: theme.sizes.explorer,
            right_width: theme.sizes.ide_right_panel,
            bottom_height: theme.sizes.bottom_panel,
            tabs: Tabs::new(),
            editor_error: None,
            save_conflict: BTreeSet::new(),
            close_confirm: None,
            project_root: None,
            gutter_bases: HashMap::new(),
            editor_watch: None,
            editor_watch_rx: None,
            editor_watch_generation: 0,
            editor_watch_files: Vec::new(),
            sample_loaded: false,
        }
    }

    /// Panel sizes for persistence: (explorer width, right width, bottom height).
    pub fn sizes(&self) -> (f32, f32, f32) {
        (self.explorer_width, self.right_width, self.bottom_height)
    }

    pub fn apply_sizes(&mut self, explorer_width: f32, right_width: f32, bottom_height: f32) {
        self.explorer_width = explorer_width;
        self.right_width = right_width;
        self.bottom_height = bottom_height;
    }

    fn sync_project(
        &mut self,
        project_root: Option<&Path>,
        sample_mode: bool,
        ctx: &egui::Context,
    ) {
        if project_root == self.project_root.as_deref() && (!sample_mode || self.sample_loaded) {
            return;
        }
        self.project_root = project_root.map(Path::to_path_buf);
        self.gutter_bases.clear();
        self.tabs = Tabs::new();
        self.editor_error = None;
        self.save_conflict.clear();
        self.close_confirm = None;
        self.editor_watch_files.clear();
        self.editor_watch_generation = self.editor_watch_generation.wrapping_add(1);
        if sample_mode {
            self.explorer.load_sample();
            self.scm.load_sample();
            self.sample_loaded = true;
            if let Some(file) = self.explorer.selected_file().map(Path::to_path_buf) {
                self.open_file(file);
            }
        } else if let Some(root) = project_root {
            self.sample_loaded = false;
            self.explorer.set_root(root, Some(ctx.clone()));
        } else {
            self.sample_loaded = false;
            self.explorer = Explorer::default();
        }
    }

    fn open_file(&mut self, path: PathBuf) {
        let result = if path.starts_with("sample-project") {
            self.open_sample_file(path)
        } else {
            self.tabs
                .open(&path)
                .map(|_| ())
                .map_err(|err| err.to_string())
        };
        match result {
            Ok(()) => self.editor_error = None,
            Err(err) => self.editor_error = Some(err),
        }
    }

    pub fn reveal(&mut self, path: &Path, line: Option<u32>) {
        self.open_file(path.to_path_buf());
        if self.editor_error.is_some() {
            return;
        }
        if let (Some(line), Some(editor)) = (line, self.tabs.active_editor()) {
            editor.reveal_line(line);
        }
    }

    /// Open a file for tests that drive the full shell input path.
    #[doc(hidden)]
    pub fn open_file_for_test(&mut self, path: PathBuf) -> Result<(), String> {
        if path.starts_with("sample-project") {
            self.open_sample_file(path)
        } else {
            self.tabs
                .open(&path)
                .map(|_| ())
                .map_err(|err| err.to_string())
        }
    }

    /// The active file and its cursor line (1-based); test-only observability.
    #[doc(hidden)]
    pub fn active_cursor_for_test(&self) -> Option<(PathBuf, usize)> {
        let editor = self.tabs.active_editor_ref()?;
        let (line, _) = editor.document().line_col(editor.cursor());
        Some((editor.document().path().to_path_buf(), line + 1))
    }

    /// Whether the active editor is dirty; test-only observability.
    #[doc(hidden)]
    pub fn active_dirty_for_test(&self) -> bool {
        self.tabs
            .active_editor_ref()
            .is_some_and(|editor| editor.document().is_dirty())
    }

    /// Gutter mark on one active-editor line; test-only observability.
    #[doc(hidden)]
    pub fn active_gutter_mark_for_test(&self, line: usize) -> Option<crate::editor::GutterMark> {
        self.tabs
            .active_editor_ref()
            .and_then(|editor| editor.gutter_marks())
            .and_then(|marks| marks.at(line))
    }

    fn open_sample_file(&mut self, path: PathBuf) -> Result<(), String> {
        if self.tabs.activate_path(&path).is_some() {
            return Ok(());
        }
        let text = sample_text_for_path(&path);
        let mut editor = Editor::from_text(&path, text);
        if file_name(&path) == "page.tsx" {
            editor.set_uncommitted_base(SAMPLE_PAGE_USER_BASE);
            editor.set_agent_base(SAMPLE_PAGE_USER_BASE);
            editor.set_agent_result_base(SAMPLE_PAGE_AGENT_RESULT);
        }
        self.tabs.push(editor);
        Ok(())
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        theme: &Theme,
        state: &mut AgentState,
        project: IdeProject<'_>,
        visibility: PanelVisibility,
        port: Option<&mut dyn AgentPort>,
    ) -> IdeOutput {
        let project_root = project.root;
        let project_name = project.name;
        let sample_mode = project.sample_mode;
        let left_visible = visibility.left;
        let bottom_visible = visibility.bottom;
        let right_visible = visibility.right;
        self.sync_project(project_root, sample_mode, ui.ctx());
        if consume_save_shortcut(ui) {
            self.save_active_editor();
        }
        self.sync_editor_watch(ui.ctx(), !sample_mode && project_root.is_some());
        let mut port = port;
        if !sample_mode {
            let terminal_project = state
                .project
                .as_ref()
                .map(|project| (project.id, project.root.clone()));
            if let Some(port) = port.as_deref_mut() {
                self.terminal.sync_project(terminal_project.clone(), port);
                self.scm
                    .sync_project(terminal_project.map(|(id, _)| id), port);
                self.scm.poll(port);
                self.sync_gutter_bases(state, project_root, port);
            }
        }
        let mut output = IdeOutput::default();
        let c = theme.colors;
        let full = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full, CornerRadius::ZERO, c.bg);

        let activity_rect = Rect::from_min_max(
            full.min,
            Pos2::new(full.left() + theme.sizes.activity_bar, full.bottom()),
        );
        let mut activity_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(activity_rect)
                .layout(*ui.layout()),
        );
        if let Some(action) = show_activity_bar(&mut activity_ui, theme, self.activity, sample_mode)
        {
            match action {
                ActivityAction::ShowSessions => output.actions.push(IdeAction::SwitchToAgentic),
                ActivityAction::ShowExplorer => self.activity = ActivityItem::Explorer,
                ActivityAction::ShowSourceControl => self.activity = ActivityItem::SourceControl,
            }
            if !left_visible && action != ActivityAction::ShowSessions {
                output.actions.push(IdeAction::ShowLeftPanel);
            }
        }

        let after_activity = full.left() + theme.sizes.activity_bar;
        let max_explorer = (full.width() * 0.36).max(180.0);
        let explorer_width = if left_visible {
            self.explorer_width.clamp(180.0, max_explorer)
        } else {
            0.0
        };
        let max_right = (full.width() * 0.45).max(300.0);
        let right_width = if right_visible {
            self.right_width.clamp(300.0, max_right)
        } else {
            0.0
        };
        self.explorer_width = explorer_width.max(if left_visible { 180.0 } else { 0.0 });
        self.right_width = right_width.max(if right_visible { 300.0 } else { 0.0 });

        let center_left = after_activity + explorer_width;
        let center_right = full.right() - right_width;
        let max_bottom = (full.height() * 0.5).max(120.0);
        let bottom_height = if bottom_visible {
            self.bottom_height.clamp(120.0, max_bottom)
        } else {
            0.0
        };
        self.bottom_height = bottom_height.max(if bottom_visible { 120.0 } else { 0.0 });

        if left_visible {
            let explorer_rect = Rect::from_min_max(
                Pos2::new(after_activity, full.top()),
                Pos2::new(center_left, full.bottom()),
            );
            let mut explorer_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(explorer_rect)
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            explorer_ui
                .painter()
                .rect_filled(explorer_rect, CornerRadius::ZERO, c.panel);
            explorer_ui.painter().vline(
                explorer_rect.right() - 0.5,
                explorer_rect.y_range(),
                Stroke::new(1.0, c.border),
            );
            if self.activity == ActivityItem::SourceControl {
                explorer_ui.add_space(theme.space.s8);
                self.scm.show(&mut explorer_ui, theme, port.as_deref_mut());
            } else if let Some(action) = self.explorer.show(&mut explorer_ui, theme) {
                match action {
                    ExplorerAction::OpenFile(path) => {
                        self.open_file(path.clone());
                        output.actions.push(IdeAction::OpenFile(path));
                    }
                    ExplorerAction::OpenFolder => output.actions.push(IdeAction::OpenFolder),
                }
            }
            output.layout_dirty |= vertical_splitter(
                ui,
                Rect::from_min_max(
                    Pos2::new(center_left - 2.0, full.top()),
                    Pos2::new(center_left + 3.0, full.bottom()),
                ),
                ui.scope_id().with("ide-explorer-splitter"),
                &mut self.explorer_width,
                180.0,
                max_explorer,
                SplitterDirection::WidenRight,
            );
        }

        if right_visible {
            let right_rect = Rect::from_min_max(
                Pos2::new(center_right, full.top()),
                Pos2::new(full.right(), full.bottom()),
            );
            let mut right_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(right_rect)
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            output.right = show_right_panel(
                &mut right_ui,
                theme,
                right_rect,
                &mut self.right_tab,
                state,
                sample_mode,
            );
            output.layout_dirty |= vertical_splitter(
                ui,
                Rect::from_min_max(
                    Pos2::new(center_right - 3.0, full.top()),
                    Pos2::new(center_right + 2.0, full.bottom()),
                ),
                ui.scope_id().with("ide-right-splitter"),
                &mut self.right_width,
                300.0,
                max_right,
                SplitterDirection::WidenLeft,
            );
        }

        let center_rect = Rect::from_min_max(
            Pos2::new(center_left, full.top()),
            Pos2::new(center_right, full.bottom()),
        );
        let editor_rect = Rect::from_min_max(
            center_rect.min,
            Pos2::new(center_rect.right(), center_rect.bottom() - bottom_height),
        );
        self.show_editor_slot(ui, theme, editor_rect, project_root);
        if bottom_visible {
            let bottom_rect = Rect::from_min_max(
                Pos2::new(center_rect.left(), center_rect.bottom() - bottom_height),
                center_rect.max,
            );
            let mut bottom_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(bottom_rect)
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            show_bottom_panel(
                &mut bottom_ui,
                theme,
                bottom_rect,
                &mut self.bottom_tab,
                &mut self.terminal,
                project_name,
                sample_mode,
                port,
            );
            output.layout_dirty |= horizontal_splitter(
                ui,
                Rect::from_min_max(
                    Pos2::new(center_rect.left(), bottom_rect.top() - 3.0),
                    Pos2::new(center_rect.right(), bottom_rect.top() + 2.0),
                ),
                ui.scope_id().with("ide-bottom-splitter"),
                &mut self.bottom_height,
                120.0,
                max_bottom,
            );
        }
        output.layout_resizing = ui.input(|input| input.pointer.any_down());
        output
    }

    /// Forward one drained port event to the IDE-owned asynchronous panes.
    pub fn apply_port_event(&mut self, event: &crate::agent::PortEvent, port: &mut dyn AgentPort) {
        self.terminal.apply_port_event(event, port);
        self.scm.apply_port_event(event, port);
        if let Some(status) = self.scm.status() {
            self.explorer
                .set_git_badges(badges_from_repo_entries(&status.entries));
        }
        self.apply_repo_gutter_event(event);
    }

    pub fn toggle_dev_server(&mut self, port: &mut dyn AgentPort) {
        self.terminal.toggle_dev(port);
    }

    pub fn start_dev_command(&mut self, command: String, port: &mut dyn AgentPort) {
        self.terminal.start_dev_command(command, port);
    }

    pub fn dev_button_state(&self) -> dev::DevButtonState {
        self.terminal.dev_button_state()
    }

    /// Draw the dev-command prompt when detection found no command.
    pub fn show_dev_prompt(
        &mut self,
        ctx: &egui::Context,
        theme: &Theme,
        anchor: Rect,
    ) -> Option<Result<String, ()>> {
        self.terminal.show_dev_prompt(ctx, theme, anchor)
    }

    /// Keep HEAD and latest-turn checkpoint bases current for every open editor. The
    /// blobs are read through the daemon; the UI never launches git itself.
    fn sync_gutter_bases(
        &mut self,
        state: &AgentState,
        project_root: Option<&Path>,
        port: &mut dyn AgentPort,
    ) {
        let Some(project) = state.project.as_ref() else {
            return;
        };
        let Some(root) = project_root else {
            return;
        };
        let turn_bases = latest_turn_bases(state, project.id);
        let paths: Vec<PathBuf> = self
            .tabs
            .editors()
            .iter()
            .map(|editor| editor.document().path().to_path_buf())
            .collect();
        for path in paths {
            let Some(relative) = repo_relative(&path, root) else {
                continue;
            };
            let request = self.gutter_bases.entry(path.clone()).or_default();
            if !request.head_requested {
                port.repo(RepoRequest::Blob {
                    project: project.id,
                    reference: RepoBlobRef::Head,
                    path: relative.clone(),
                });
                request.head_requested = true;
            }
            if request.turn_bases != turn_bases {
                request.turn_bases = turn_bases;
                if let Some(bases) = turn_bases {
                    port.repo(RepoRequest::Blob {
                        project: project.id,
                        reference: RepoBlobRef::Checkpoint {
                            session: bases.session,
                            checkpoint: bases.before,
                        },
                        path: relative.clone(),
                    });
                    if let Some(after) = bases.after {
                        port.repo(RepoRequest::Blob {
                            project: project.id,
                            reference: RepoBlobRef::Checkpoint {
                                session: bases.session,
                                checkpoint: after,
                            },
                            path: relative.clone(),
                        });
                    }
                }
                for index in 0..self.tabs.len() {
                    if self
                        .tabs
                        .editor(index)
                        .is_some_and(|editor| editor.document().path() == path)
                        && let Some(editor) = self.tabs.editor_mut(index)
                    {
                        if turn_bases.is_none() {
                            editor.clear_agent_base();
                        } else if turn_bases.and_then(|bases| bases.after).is_none() {
                            editor.clear_agent_result_base();
                        }
                    }
                }
            }
        }
    }

    /// Apply blob replies to the matching open editor. Missing blobs are treated as empty
    /// bases because that is the correct shape for newly added files; mutation failures are
    /// reported by the source-control panel rather than duplicated here.
    fn apply_repo_gutter_event(&mut self, event: &crate::agent::PortEvent) {
        let crate::agent::PortEvent::Command {
            operation: crate::agent::PortOperation::Repo,
            result:
                Ok(crate::agent::PortOutcome::Repo {
                    request:
                        RepoRequest::Blob {
                            reference, path, ..
                        },
                    reply,
                }),
            ..
        } = event
        else {
            if let crate::agent::PortEvent::Command {
                operation: crate::agent::PortOperation::Repo,
                result:
                    Ok(crate::agent::PortOutcome::Repo {
                        reply:
                            forge_core::ipc_repo::RepoReply {
                                result:
                                    Ok(RepoOutcome::Committed { .. } | RepoOutcome::BranchSwitched),
                            },
                        ..
                    }),
                ..
            } = event
            {
                for request in self.gutter_bases.values_mut() {
                    request.head_requested = false;
                }
            }
            return;
        };
        let text = match &reply.result {
            Ok(RepoOutcome::Blob { data, .. }) => String::from_utf8_lossy(data).into_owned(),
            _ => String::new(),
        };
        let Some(root) = self.project_root.clone() else {
            return;
        };
        for index in 0..self.tabs.len() {
            let matches_path = self
                .tabs
                .editor(index)
                .and_then(|editor| repo_relative(editor.document().path(), &root))
                .is_some_and(|relative| relative == *path);
            if !matches_path {
                continue;
            }
            let absolute = self
                .tabs
                .editor(index)
                .map(|editor| editor.document().path().to_path_buf());
            let Some(editor) = self.tabs.editor_mut(index) else {
                continue;
            };
            match *reference {
                RepoBlobRef::Head => editor.set_uncommitted_base(text.clone()),
                RepoBlobRef::Checkpoint {
                    session,
                    checkpoint,
                } => {
                    let current = absolute
                        .as_ref()
                        .and_then(|path| self.gutter_bases.get(path))
                        .and_then(|request| request.turn_bases);
                    if let Some(bases) = current
                        && bases.session == session
                    {
                        if checkpoint == bases.before {
                            editor.set_agent_base(text.clone());
                        }
                        if bases.after == Some(checkpoint) {
                            editor.set_agent_result_base(text.clone());
                        }
                    }
                }
            }
        }
    }

    fn sync_editor_watch(&mut self, ctx: &egui::Context, enabled: bool) {
        if !enabled {
            self.editor_watch = None;
            self.editor_watch_rx = None;
            self.editor_watch_files.clear();
            return;
        }
        if self.editor_watch.is_none() {
            let (worker, rx) = EditorWatchWorker::start(ctx.clone());
            self.editor_watch = Some(worker);
            self.editor_watch_rx = Some(rx);
            self.editor_watch_files.clear();
        }
        let files: Vec<(PathBuf, Option<u64>)> = self
            .tabs
            .editors()
            .iter()
            .map(|editor| {
                (
                    editor.document().path().to_path_buf(),
                    editor.document().disk_fingerprint(),
                )
            })
            .collect();
        if files != self.editor_watch_files {
            self.editor_watch_generation = self.editor_watch_generation.wrapping_add(1);
            if let Some(worker) = &self.editor_watch {
                worker.send(EditorWatchCommand::SetFiles {
                    generation: self.editor_watch_generation,
                    files: files.clone(),
                });
            }
            self.editor_watch_files = files;
        }
        let Some(rx) = &self.editor_watch_rx else {
            return;
        };
        let mut updates = Vec::new();
        while let Ok(update) = rx.try_recv() {
            if update.generation == self.editor_watch_generation {
                updates.push(update);
            }
        }
        for update in updates {
            self.apply_editor_watch_update(update);
        }
    }

    fn apply_editor_watch_update(&mut self, update: EditorWatchUpdate) {
        for (path, _disk) in update.changed {
            let Some(index) = self
                .tabs
                .editors()
                .iter()
                .position(|editor| editor.document().path() == path)
            else {
                continue;
            };
            let dirty = self
                .tabs
                .editor(index)
                .is_some_and(|editor| editor.document().is_dirty());
            if dirty {
                self.save_conflict.insert(path);
                continue;
            }
            let result = self
                .tabs
                .editor_mut(index)
                .map(|editor| editor.reload_discarding_changes());
            match result {
                Some(Ok(())) => {
                    self.save_conflict.remove(&path);
                }
                Some(Err(err)) => self.editor_error = Some(err.to_string()),
                None => {}
            }
        }
    }

    fn save_active_editor(&mut self) {
        let Some(path) = self.tabs.active_path().map(Path::to_path_buf) else {
            return;
        };
        let Some(editor) = self.tabs.active_editor() else {
            return;
        };
        match editor.save() {
            Ok(SaveOutcome::Conflict) => {
                self.save_conflict.insert(path);
            }
            Ok(SaveOutcome::Saved) => {
                self.save_conflict.remove(&path);
                self.scm.request_refresh();
            }
            Ok(SaveOutcome::Unchanged) => {
                self.save_conflict.remove(&path);
            }
            Ok(SaveOutcome::ReadOnly) => {
                self.editor_error = Some(format!("{} is read-only", file_name(&path)));
            }
            Err(err) => self.editor_error = Some(err.to_string()),
        }
    }

    fn show_editor_slot(
        &mut self,
        ui: &mut Ui,
        theme: &Theme,
        rect: Rect,
        project_root: Option<&Path>,
    ) {
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, theme.colors.bg);
        let mut editor_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::LEFT)),
        );
        editor_ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        self.show_read_only_bar(&mut editor_ui, theme);
        self.show_editor_error_bar(&mut editor_ui, theme);
        self.show_close_confirm_bar(&mut editor_ui, theme);
        self.show_save_conflict_bar(&mut editor_ui, theme);
        let output = self.tabs.show(&mut editor_ui, theme, project_root);
        self.handle_tabs_output(output);
    }

    fn show_read_only_bar(&self, ui: &mut Ui, theme: &Theme) {
        let Some(reason) = self
            .tabs
            .active_editor_ref()
            .and_then(|editor| editor.document().read_only())
        else {
            return;
        };
        let message = match reason {
            ReadOnlyReason::NotUtf8 => "Not valid UTF-8 — read-only lossy view",
            ReadOnlyReason::MixedLineEndings => {
                "Mixed line endings — read-only so unrelated lines are not rewritten"
            }
        };
        editor_bar(ui, theme, |ui| {
            ui.label(
                egui::RichText::new(message)
                    .color(theme.colors.warn)
                    .size(theme.text.small),
            );
        });
    }

    fn show_editor_error_bar(&mut self, ui: &mut Ui, theme: &Theme) {
        let Some(message) = self.editor_error.clone() else {
            return;
        };
        let mut dismiss = false;
        editor_bar(ui, theme, |ui| {
            ui.label(
                egui::RichText::new(message)
                    .color(theme.colors.error)
                    .size(theme.text.small),
            );
            let dismiss_button = ui.button("×");
            AgentControl::button("editor.error.dismiss", "Dismiss error")
                .attach(ui, &dismiss_button);
            if dismiss_button.clicked() {
                dismiss = true;
            }
        });
        if dismiss {
            self.editor_error = None;
        }
    }

    fn show_close_confirm_bar(&mut self, ui: &mut Ui, theme: &Theme) {
        let Some(index) = self.close_confirm else {
            return;
        };
        let Some(editor) = self.tabs.editor(index) else {
            self.close_confirm = None;
            return;
        };
        if !editor.document().is_dirty() {
            self.close_confirm = None;
            return;
        }
        let name = file_name(editor.document().path());
        let mut choice = CloseChoice::Pending;
        editor_bar(ui, theme, |ui| {
            ui.label(
                egui::RichText::new(format!("{name} has unsaved changes"))
                    .color(theme.colors.text)
                    .size(theme.text.small),
            );
            let save_close = ui.button("Save + Close");
            AgentControl::button("editor.close.save", "Save + Close").attach(ui, &save_close);
            if save_close.clicked() {
                choice = CloseChoice::SaveClose;
            }
            let discard = ui.button("Close without saving");
            AgentControl::button("editor.close.discard", "Close without saving")
                .protected()
                .attach(ui, &discard);
            if discard.clicked() {
                choice = CloseChoice::Discard;
            }
            let cancel = ui.button("Cancel");
            AgentControl::button("editor.close.cancel", "Cancel").attach(ui, &cancel);
            if cancel.clicked() {
                choice = CloseChoice::Cancel;
            }
        });
        match choice {
            CloseChoice::Pending | CloseChoice::Cancel => {
                if choice == CloseChoice::Cancel {
                    self.close_confirm = None;
                }
            }
            CloseChoice::Discard => {
                self.tabs.close(index);
                self.close_confirm = None;
            }
            CloseChoice::SaveClose => {
                let path = self
                    .tabs
                    .editor(index)
                    .map(|editor| editor.document().path().to_path_buf());
                let outcome = self.tabs.editor_mut(index).map(|editor| editor.save());
                match outcome {
                    Some(Ok(SaveOutcome::Saved | SaveOutcome::Unchanged)) => {
                        self.tabs.close(index);
                        self.close_confirm = None;
                    }
                    Some(Ok(SaveOutcome::Conflict)) => {
                        if let Some(path) = path {
                            self.save_conflict.insert(path);
                        }
                        self.close_confirm = None;
                    }
                    Some(Ok(SaveOutcome::ReadOnly)) => {
                        self.editor_error = Some(format!("{name} is read-only"));
                    }
                    Some(Err(err)) => self.editor_error = Some(err.to_string()),
                    None => self.close_confirm = None,
                }
            }
        }
    }

    fn show_save_conflict_bar(&mut self, ui: &mut Ui, theme: &Theme) {
        let Some(conflict_path) = self
            .tabs
            .active_path()
            .filter(|path| self.save_conflict.contains(*path))
            .map(Path::to_path_buf)
        else {
            return;
        };
        let name = file_name(&conflict_path);
        let mut choice = ConflictChoice::Pending;
        editor_bar(ui, theme, |ui| {
            ui.label(
                egui::RichText::new("File changed on disk —".to_owned())
                    .color(theme.colors.warn)
                    .size(theme.text.small),
            );
            let reload = ui.button("Reload");
            AgentControl::button("editor.conflict.reload", "Reload")
                .protected()
                .attach(ui, &reload);
            if reload.clicked() {
                choice = ConflictChoice::Reload;
            }
            let overwrite = ui.button("Overwrite");
            AgentControl::button("editor.conflict.overwrite", "Overwrite")
                .protected()
                .attach(ui, &overwrite);
            if overwrite.clicked() {
                choice = ConflictChoice::Overwrite;
            }
            let later = ui.button("Compare later");
            AgentControl::button("editor.conflict.later", "Compare later").attach(ui, &later);
            if later.clicked() {
                choice = ConflictChoice::CompareLater;
            }
        });
        match choice {
            ConflictChoice::Pending => {}
            ConflictChoice::CompareLater => {
                self.save_conflict.remove(&conflict_path);
            }
            ConflictChoice::Reload => {
                let result = self
                    .tabs
                    .active_editor()
                    .map(|editor| editor.reload_discarding_changes());
                match result {
                    Some(Ok(())) => {
                        self.save_conflict.remove(&conflict_path);
                    }
                    Some(Err(err)) => self.editor_error = Some(err.to_string()),
                    None => {
                        self.save_conflict.remove(&conflict_path);
                    }
                }
            }
            ConflictChoice::Overwrite => {
                let result = self
                    .tabs
                    .active_editor()
                    .map(|editor| editor.save_with_mode(SaveMode::Overwrite));
                match result {
                    Some(Ok(SaveOutcome::Saved | SaveOutcome::Unchanged)) => {
                        self.save_conflict.remove(&conflict_path);
                    }
                    Some(Ok(SaveOutcome::Conflict)) => {}
                    Some(Ok(SaveOutcome::ReadOnly)) => {
                        self.editor_error = Some(format!("{name} is read-only"));
                    }
                    Some(Err(err)) => self.editor_error = Some(err.to_string()),
                    None => {
                        self.save_conflict.remove(&conflict_path);
                    }
                }
            }
        }
    }

    fn handle_tabs_output(&mut self, output: crate::editor::TabsOutput) {
        if let Some(outcome) = output.editor.save_outcome {
            let active_path = self.tabs.active_path().map(Path::to_path_buf);
            match outcome {
                SaveOutcome::Conflict => {
                    if let Some(path) = active_path {
                        self.save_conflict.insert(path);
                    }
                }
                SaveOutcome::Saved | SaveOutcome::Unchanged => {
                    if let Some(path) = active_path {
                        self.save_conflict.remove(&path);
                    }
                    if outcome == SaveOutcome::Saved {
                        self.scm.request_refresh();
                    }
                }
                SaveOutcome::ReadOnly => {
                    self.editor_error = Some("This file is read-only".to_owned());
                }
            }
        }
        if let Some(error) = output.editor.save_error {
            self.editor_error = Some(error);
        }
        if let Some(index) = output.close_requested {
            if self
                .tabs
                .editor(index)
                .is_some_and(|editor| editor.document().is_dirty())
            {
                self.close_confirm = Some(index);
            } else {
                self.tabs.close(index);
            }
        }
    }
}

fn latest_turn_bases(state: &AgentState, project: ProjectId) -> Option<AgentTurnBases> {
    let selected = state.selected.and_then(|selected| {
        state
            .sessions
            .iter()
            .find(|row| row.session.id == selected && row.session.project == project)
    });
    let fallback = || {
        state
            .sessions
            .iter()
            .filter(|row| row.session.project == project)
            .max_by_key(|row| row.checkpoint.unwrap_or(0))
    };
    let row = selected.or_else(fallback)?;
    let session = row.session.id;
    let running = state
        .session_ui
        .get(&session)
        .is_some_and(|ui| ui.running_turn.is_some());
    if running {
        return Some(AgentTurnBases {
            session,
            before: row.checkpoint.unwrap_or(0),
            after: None,
        });
    }
    let after = row.checkpoint?;
    Some(AgentTurnBases {
        session,
        before: after.saturating_sub(1),
        after: Some(after),
    })
}

fn repo_relative(path: &Path, root: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for component in relative.components() {
        if let std::path::Component::Normal(part) = component {
            parts.push(part.to_string_lossy().into_owned());
        } else {
            return None;
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

#[derive(Clone, Copy)]
enum SplitterDirection {
    WidenRight,
    WidenLeft,
}

fn vertical_splitter(
    ui: &mut Ui,
    rect: Rect,
    id: egui::Id,
    width: &mut f32,
    min: f32,
    max: f32,
    direction: SplitterDirection,
) -> bool {
    let response = ui.interact(rect, id, Sense::drag());
    view_only(ui, &response, "panel splitter");
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    if response.dragged() {
        let delta = ui.input(|input| input.pointer.delta().x);
        match direction {
            SplitterDirection::WidenRight => *width += delta,
            SplitterDirection::WidenLeft => *width -= delta,
        }
        *width = width.clamp(min, max);
    }
    response.dragged()
}

fn horizontal_splitter(
    ui: &mut Ui,
    rect: Rect,
    id: egui::Id,
    height: &mut f32,
    min: f32,
    max: f32,
) -> bool {
    let response = ui.interact(rect, id, Sense::drag());
    view_only(ui, &response, "panel splitter");
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
    }
    if response.dragged() {
        let delta = ui.input(|input| input.pointer.delta().y);
        *height = (*height - delta).clamp(min, max);
    }
    response.dragged()
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

const SAMPLE_PAGE_CURRENT: &str = r#"import { getPosts } from '@/lib/posts'
import { Pager } from '@/ui/Pager'

const PER_PAGE = 10

export default async function BlogPage({ searchParams }) {
  const page = Number(searchParams.page ?? 1)
  const { posts, total } = await getPosts({ page, perPage: PER_PAGE })

  return (
    <main className="blog">
      {posts.map(p => <PostCard key={p.slug} post={p} />)}
      {/* hidden when there is a single page */}
      <Pager page={page} total={total} />
    </main>
  )
}
"#;

const SAMPLE_PAGE_AGENT_RESULT: &str = r#"import { getPosts } from '@/lib/posts'
import { Pager } from '@/ui/Pager'

const PER_PAGE = 10

export default async function BlogPage({ searchParams }) {
  const page = Number(searchParams.page ?? 1)
  const { posts, total } = await getPosts({ page, perPage: PER_PAGE })

  return (
    <main className="blog">
      {posts.map(p => <PostCard key={p.slug} post={p} />)}
      {/* hidden when there is a single page */}
    </main>
  )
}
"#;

const SAMPLE_PAGE_USER_BASE: &str = r#"import { getPosts } from '@/lib/posts'
import { Pager } from '@/ui/Pager'

export default async function BlogPage({ searchParams }) {
  const { posts, total } = await getPosts()

  return (
    <main className="blog">
      {posts.map(p => <PostCard key={p.slug} post={p} />)}
    </main>
  )
}
"#;

fn sample_text_for_path(path: &Path) -> &'static str {
    match file_name(path).as_str() {
        "page.tsx" => SAMPLE_PAGE_CURRENT,
        "posts.ts" => {
            r#"export type Post = { slug: string; title: string; date: string }

export async function getPosts({ page = 1, perPage = 10 } = {}) {
  const posts = await readPosts()
  return { posts: posts.slice((page - 1) * perPage, page * perPage), total: posts.length }
}
"#
        }
        "Pager.tsx" => {
            r#"export function Pager({ page, total }: { page: number; total: number }) {
  if (total <= 1) return null
  return <nav aria-label="Pages">Page {page} of {total}</nav>
}
"#
        }
        "layout.tsx" => {
            r#"export default function BlogLayout({ children }: { children: React.ReactNode }) {
  return <section className="blog-shell">{children}</section>
}
"#
        }
        "Header.tsx" => {
            r#"export function Header() {
  return <header className="site-header">nedware</header>
}
"#
        }
        _ => "// Sample fixture for Forge screenshots\n",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConflictChoice {
    Pending,
    Reload,
    Overwrite,
    CompareLater,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseChoice {
    Pending,
    SaveClose,
    Discard,
    Cancel,
}

fn editor_bar(ui: &mut Ui, theme: &Theme, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(theme.colors.surface_2)
        .stroke(Stroke::new(1.0, theme.colors.border_strong))
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme.space.s8;
                add(ui);
            });
        });
}

#[cfg(test)]
mod tests {
    use forge_core::agent::{SessionRow, SessionSettings, SessionStatus};
    use forge_core::{Project, Session, now_ms};

    use super::*;
    use crate::agent::FakePort;
    use crate::agent::state::SessionUi;
    use crate::editor::Editor;

    fn session_row(project: ProjectId, session: SessionId, checkpoint: Option<u32>) -> SessionRow {
        let now = now_ms();
        SessionRow {
            session: Session {
                id: session,
                project,
                title: "session".to_owned(),
                created_at_ms: now,
            },
            status: SessionStatus::Idle,
            last_active_ms: now,
            checkpoint,
            settings: SessionSettings::default(),
        }
    }

    fn has_checkpoint_request(port: &FakePort, session: SessionId, checkpoint: u32) -> bool {
        port.repo_requests().iter().any(|request| {
            matches!(
                request,
                RepoRequest::Blob {
                    reference: RepoBlobRef::Checkpoint { session: s, checkpoint: n },
                    path,
                    ..
                } if *s == session && *n == checkpoint && path == "src/lib.rs"
            )
        })
    }

    #[test]
    fn gutter_bases_follow_checkpoints() {
        let theme = Theme::forge_dark();
        let mut ide = IdeLayout::new(&theme);
        let root = PathBuf::from("repo");
        let file = root.join("src").join("lib.rs");
        ide.project_root = Some(root.clone());
        ide.tabs.push(Editor::from_text(&file, "current\n"));

        let project = Project {
            id: ProjectId(4),
            root: root.clone(),
            name: "repo".to_owned(),
            created_at_ms: now_ms(),
        };
        let session = SessionId(9);
        let mut state = AgentState {
            project: Some(project),
            selected: Some(session),
            sessions: vec![session_row(ProjectId(4), session, Some(1))],
            ..AgentState::default()
        };
        let mut port = FakePort::new();

        ide.sync_gutter_bases(&state, Some(root.as_path()), &mut port);

        assert!(
            port.repo_requests().iter().any(|request| matches!(
                request,
                RepoRequest::Blob {
                    reference: RepoBlobRef::Head,
                    path,
                    ..
                } if path == "src/lib.rs"
            )),
            "HEAD base was not requested: {:?}",
            port.repo_requests()
        );
        assert!(
            has_checkpoint_request(&port, session, 0),
            "the pre-turn checkpoint was not requested: {:?}",
            port.repo_requests()
        );
        assert!(
            has_checkpoint_request(&port, session, 1),
            "the post-turn checkpoint was not requested: {:?}",
            port.repo_requests()
        );

        state.sessions = vec![session_row(ProjectId(4), session, Some(2))];
        ide.sync_gutter_bases(&state, Some(root.as_path()), &mut port);
        assert!(
            has_checkpoint_request(&port, session, 1),
            "the new pre-turn checkpoint did not replace the stale one: {:?}",
            port.repo_requests()
        );
        assert!(
            has_checkpoint_request(&port, session, 2),
            "the new post-turn checkpoint was not requested: {:?}",
            port.repo_requests()
        );

        state.session_ui.insert(
            session,
            crate::agent::state::SessionUi {
                running_turn: Some(forge_core::agent::TurnId(7)),
                ..SessionUi::default()
            },
        );
        let running = latest_turn_bases(&state, ProjectId(4)).expect("running bases");
        assert_eq!(running.before, 2);
        assert_eq!(running.after, None);
    }
}
