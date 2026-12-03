//! IDE mode: activity bar, Explorer, editor slot, bottom panel and Agent | Heads panel.

pub mod activity;
pub mod bottom;
pub mod dev;
pub mod explorer;
pub mod right;
pub mod terminal_view;

use std::path::{Path, PathBuf};

use egui::{CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, vec2};
use serde::{Deserialize, Serialize};

use activity::{ActivityAction, ActivityItem, show_activity_bar};
use bottom::{BottomTab, show_bottom_panel};
use explorer::{Explorer, ExplorerAction};
use right::{RightPanelOutput, RightTab, show_right_panel};
use terminal_view::TerminalView;

use crate::agent::AgentPort;
use crate::agent::state::AgentState;
use crate::editor::{Editor, SaveMode, SaveOutcome, Tabs};
use crate::theme::Theme;

/// The Code app's two layouts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutMode {
    /// The M3 sessions/transcript layout.
    #[default]
    Agentic,
    /// The IDE layout.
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

/// Actions IDE mode asks the shell to perform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdeAction {
    OpenFile(PathBuf),
    OpenFolder,
    SwitchToAgentic,
}

/// Project context the IDE renders.
#[derive(Clone, Copy, Debug, Default)]
pub struct IdeProject<'a> {
    pub root: Option<&'a Path>,
    pub name: Option<&'a str>,
    pub sample_mode: bool,
}

/// Which IDE panes are visible this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PanelVisibility {
    pub left: bool,
    pub bottom: bool,
    pub right: bool,
}

/// What one IDE frame produced.
#[derive(Debug, Default)]
pub struct IdeOutput {
    pub actions: Vec<IdeAction>,
    pub right: RightPanelOutput,
    pub layout_dirty: bool,
    pub layout_resizing: bool,
}

/// IDE layout state. The editor tabs own open document buffers; the Explorer owns file rows.
pub struct IdeLayout {
    pub explorer: Explorer,
    pub right_tab: RightTab,
    pub bottom_tab: BottomTab,
    pub terminal: TerminalView,
    pub explorer_width: f32,
    pub right_width: f32,
    pub bottom_height: f32,
    tabs: Tabs,
    editor_error: Option<String>,
    save_conflict: Option<PathBuf>,
    close_confirm: Option<usize>,
    project_root: Option<PathBuf>,
    sample_loaded: bool,
}

impl IdeLayout {
    pub fn new(theme: &Theme) -> Self {
        Self {
            explorer: Explorer::default(),
            right_tab: RightTab::Agent,
            bottom_tab: BottomTab::Terminal,
            terminal: TerminalView::new(),
            explorer_width: theme.sizes.explorer,
            right_width: theme.sizes.ide_right_panel,
            bottom_height: theme.sizes.bottom_panel,
            tabs: Tabs::new(),
            editor_error: None,
            save_conflict: None,
            close_confirm: None,
            project_root: None,
            sample_loaded: false,
        }
    }

    /// Snapshot panel sizes for persistence.
    pub fn sizes(&self) -> (f32, f32, f32) {
        (self.explorer_width, self.right_width, self.bottom_height)
    }

    /// Apply persisted panel sizes.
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
        self.tabs = Tabs::new();
        self.editor_error = None;
        self.save_conflict = None;
        self.close_confirm = None;
        if sample_mode {
            self.explorer.load_sample();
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

    fn open_sample_file(&mut self, path: PathBuf) -> Result<(), String> {
        if self.tabs.activate_path(&path).is_some() {
            return Ok(());
        }
        let text = sample_text_for_path(&path);
        let mut editor = Editor::from_text(&path, text);
        if file_name(&path) == "page.tsx" {
            editor.set_uncommitted_base(SAMPLE_PAGE_USER_BASE);
            editor.set_agent_base(SAMPLE_PAGE_AGENT_BASE);
        }
        self.tabs.push(editor);
        Ok(())
    }

    /// Draw the IDE inside the central region.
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
        let mut port = port;
        if !sample_mode {
            let terminal_project = state
                .project
                .as_ref()
                .map(|project| (project.id, project.root.clone()));
            if let Some(port) = port.as_deref_mut() {
                self.terminal.sync_project(terminal_project, port);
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
        if let Some(action) = show_activity_bar(&mut activity_ui, theme, ActivityItem::Explorer) {
            match action {
                ActivityAction::ShowSessions => output.actions.push(IdeAction::SwitchToAgentic),
                ActivityAction::ShowExplorer => {}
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
            if let Some(action) = self.explorer.show(&mut explorer_ui, theme) {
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

    /// Forward one drained terminal port event.
    pub fn apply_terminal_event(
        &mut self,
        event: &crate::agent::PortEvent,
        port: &mut dyn AgentPort,
    ) {
        self.terminal.apply_port_event(event, port);
    }

    /// Start or stop the project's dev server.
    pub fn toggle_dev_server(&mut self, port: &mut dyn AgentPort) {
        self.terminal.toggle_dev(port);
    }

    /// Start an explicitly entered dev command.
    pub fn start_dev_command(&mut self, command: String, port: &mut dyn AgentPort) {
        self.terminal.start_dev_command(command, port);
    }

    /// The dev button state for the title bar.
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
        self.show_editor_error_bar(&mut editor_ui, theme);
        self.show_close_confirm_bar(&mut editor_ui, theme);
        self.show_save_conflict_bar(&mut editor_ui, theme);
        let output = self.tabs.show(&mut editor_ui, theme, project_root);
        self.handle_tabs_output(output);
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
            if ui.button("×").clicked() {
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
            if ui.button("Save + Close").clicked() {
                choice = CloseChoice::SaveClose;
            }
            if ui.button("Close without saving").clicked() {
                choice = CloseChoice::Discard;
            }
            if ui.button("Cancel").clicked() {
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
                        self.save_conflict = path;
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
        let Some(conflict_path) = self.save_conflict.clone() else {
            return;
        };
        if self.tabs.active_path() != Some(conflict_path.as_path()) {
            return;
        }
        let name = file_name(&conflict_path);
        let mut choice = ConflictChoice::Pending;
        editor_bar(ui, theme, |ui| {
            ui.label(
                egui::RichText::new("File changed on disk —".to_owned())
                    .color(theme.colors.warn)
                    .size(theme.text.small),
            );
            if ui.button("Reload").clicked() {
                choice = ConflictChoice::Reload;
            }
            if ui.button("Overwrite").clicked() {
                choice = ConflictChoice::Overwrite;
            }
            if ui.button("Compare later").clicked() {
                choice = ConflictChoice::CompareLater;
            }
        });
        match choice {
            ConflictChoice::Pending => {}
            ConflictChoice::CompareLater => self.save_conflict = None,
            ConflictChoice::Reload => {
                let result = self
                    .tabs
                    .active_editor()
                    .map(|editor| editor.reload_discarding_changes());
                match result {
                    Some(Ok(())) => self.save_conflict = None,
                    Some(Err(err)) => self.editor_error = Some(err.to_string()),
                    None => self.save_conflict = None,
                }
            }
            ConflictChoice::Overwrite => {
                let result = self
                    .tabs
                    .active_editor()
                    .map(|editor| editor.save_with_mode(SaveMode::Overwrite));
                match result {
                    Some(Ok(SaveOutcome::Saved | SaveOutcome::Unchanged)) => {
                        self.save_conflict = None;
                    }
                    Some(Ok(SaveOutcome::Conflict)) => {}
                    Some(Ok(SaveOutcome::ReadOnly)) => {
                        self.editor_error = Some(format!("{name} is read-only"));
                    }
                    Some(Err(err)) => self.editor_error = Some(err.to_string()),
                    None => self.save_conflict = None,
                }
            }
        }
    }

    fn handle_tabs_output(&mut self, output: crate::editor::TabsOutput) {
        if let Some(outcome) = output.editor.save_outcome {
            let active_path = self.tabs.active_path().map(Path::to_path_buf);
            match outcome {
                SaveOutcome::Conflict => self.save_conflict = active_path,
                SaveOutcome::Saved | SaveOutcome::Unchanged => {
                    if self.save_conflict == active_path {
                        self.save_conflict = None;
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

const SAMPLE_PAGE_AGENT_BASE: &str = r#"import { getPosts } from '@/lib/posts'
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
