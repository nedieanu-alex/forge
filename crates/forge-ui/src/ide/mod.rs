//! IDE mode: activity bar, Explorer, editor slot, bottom panel and Agent | Heads panel.

pub mod activity;
pub mod bottom;
pub mod explorer;
pub mod right;

use std::path::{Path, PathBuf};

use egui::{Align2, Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, vec2};
use serde::{Deserialize, Serialize};

use activity::{ActivityAction, ActivityItem, show_activity_bar};
use bottom::{BottomTab, show_bottom_panel};
use explorer::{Explorer, ExplorerAction};
use right::{RightPanelOutput, RightTab, show_right_panel};

use crate::agent::state::AgentState;
use crate::theme::{Theme, font_regular};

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

/// IDE layout state. Files are represented by paths only; S4 owns document contents.
pub struct IdeLayout {
    pub explorer: Explorer,
    pub right_tab: RightTab,
    pub bottom_tab: BottomTab,
    pub explorer_width: f32,
    pub right_width: f32,
    pub bottom_height: f32,
    open_files: Vec<PathBuf>,
    active_file: Option<PathBuf>,
    project_root: Option<PathBuf>,
    sample_loaded: bool,
}

impl IdeLayout {
    pub fn new(theme: &Theme) -> Self {
        Self {
            explorer: Explorer::default(),
            right_tab: RightTab::Agent,
            bottom_tab: BottomTab::Terminal,
            explorer_width: theme.sizes.explorer,
            right_width: theme.sizes.ide_right_panel,
            bottom_height: theme.sizes.bottom_panel,
            open_files: Vec::new(),
            active_file: None,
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
        self.open_files.clear();
        self.active_file = None;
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
        if !self.open_files.contains(&path) {
            self.open_files.push(path.clone());
        }
        self.active_file = Some(path);
    }

    /// Draw the IDE inside the central region.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        theme: &Theme,
        state: &mut AgentState,
        project: IdeProject<'_>,
        visibility: PanelVisibility,
    ) -> IdeOutput {
        let project_root = project.root;
        let project_name = project.name;
        let sample_mode = project.sample_mode;
        let left_visible = visibility.left;
        let bottom_visible = visibility.bottom;
        let right_visible = visibility.right;
        self.sync_project(project_root, sample_mode, ui.ctx());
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
        show_editor_slot(
            ui,
            theme,
            editor_rect,
            project_root,
            &self.open_files,
            self.active_file.as_deref(),
            sample_mode,
        );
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
                project_name,
                sample_mode,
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

fn breadcrumb(project_root: Option<&Path>, path: &Path) -> String {
    let rel = project_root
        .and_then(|root| path.strip_prefix(root).ok())
        .unwrap_or(path);
    rel.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join(" › ")
}

fn editor_tabs(
    ui: &mut Ui,
    theme: &Theme,
    rect: Rect,
    open_files: &[PathBuf],
    active: Option<&Path>,
    sample_mode: bool,
) {
    let c = theme.colors;
    ui.painter().rect_filled(rect, CornerRadius::ZERO, c.panel);
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, c.border),
    );
    let mut x = rect.left();
    for path in open_files {
        let label = file_name(path);
        let is_active = active == Some(path.as_path());
        let width = label.len() as f32 * theme.text.small * 0.55 + theme.space.s22 * 2.0;
        let tab = Rect::from_min_size(Pos2::new(x, rect.top()), vec2(width, rect.height()));
        if is_active {
            ui.painter().rect_filled(tab, CornerRadius::ZERO, c.bg);
            ui.painter()
                .hline(tab.x_range(), tab.top() + 0.5, Stroke::new(1.0, c.text));
        }
        ui.painter()
            .vline(tab.right() - 0.5, tab.y_range(), Stroke::new(1.0, c.border));
        ui.painter().text(
            Pos2::new(tab.left() + theme.space.s12, tab.center().y),
            Align2::LEFT_CENTER,
            label,
            font_regular(theme.text.small),
            if is_active { c.text } else { c.text_muted },
        );
        if is_active {
            ui.painter().text(
                Pos2::new(tab.right() - theme.space.s12, tab.center().y),
                Align2::RIGHT_CENTER,
                "×",
                font_regular(theme.text.small),
                c.text_muted,
            );
        }
        x += width;
    }
    if sample_mode {
        for label in ["posts.ts", "Pager.tsx · Head 2 diff"] {
            let width = label.len() as f32 * theme.text.small * 0.55 + theme.space.s22 * 2.0;
            let tab = Rect::from_min_size(Pos2::new(x, rect.top()), vec2(width, rect.height()));
            ui.painter()
                .vline(tab.right() - 0.5, tab.y_range(), Stroke::new(1.0, c.border));
            ui.painter().text(
                Pos2::new(tab.left() + theme.space.s12, tab.center().y),
                Align2::LEFT_CENTER,
                label,
                font_regular(theme.text.small),
                c.text_muted,
            );
            x += width;
        }
    }
}

fn sample_segments(theme: &Theme) -> Vec<Vec<(Color32, &'static str)>> {
    let s = theme.syntax;
    vec![
        vec![
            (s.keyword, "import"),
            (s.text, " { getPosts } "),
            (s.keyword, "from"),
            (s.string, " '@/lib/posts'"),
        ],
        vec![
            (s.keyword, "import"),
            (s.text, " { Pager } "),
            (s.keyword, "from"),
            (s.string, " '@/ui/Pager'"),
        ],
        vec![],
        vec![
            (s.keyword, "const"),
            (s.text, " PER_PAGE = "),
            (s.number, "10"),
        ],
        vec![],
        vec![
            (s.keyword, "export default async function"),
            (s.function, " BlogPage"),
            (s.text, "({ searchParams }) {"),
        ],
        vec![
            (s.text, "  "),
            (s.keyword, "const"),
            (s.text, " page = Number(searchParams.page ?? "),
            (s.number, "1"),
            (s.text, ")"),
        ],
        vec![
            (s.text, "  "),
            (s.keyword, "const"),
            (s.text, " { posts, total } = "),
            (s.keyword, "await"),
            (s.function, " getPosts"),
            (s.text, "({ page, perPage: PER_PAGE })"),
        ],
        vec![],
        vec![(s.text, "  "), (s.keyword, "return"), (s.text, " (")],
        vec![
            (s.text, "    <"),
            (s.function, "main"),
            (s.text, " className="),
            (s.string, "\"blog\""),
            (s.text, ">"),
        ],
        vec![
            (s.text, "      {posts.map(p => <"),
            (s.function, "PostCard"),
            (s.text, " key={p.slug} post={p} />)}"),
        ],
        vec![(
            s.comment,
            "      {/* hidden when there is a single page */}",
        )],
        vec![
            (s.text, "      <"),
            (s.function, "Pager"),
            (s.text, " page={page} total={total} />"),
        ],
        vec![(s.text, "    </"), (s.function, "main"), (s.text, ">")],
        vec![(s.text, "  )")],
        vec![(s.text, "}")],
    ]
}

fn sample_editor(ui: &mut Ui, theme: &Theme, rect: Rect) {
    let c = theme.colors;
    let mono = egui::FontId::monospace(theme.text.editor);
    let lines = sample_segments(theme);
    let line_height = theme.text.editor_line;
    for (index, parts) in lines.iter().enumerate() {
        let top = rect.top() + theme.space.s8 + index as f32 * line_height;
        if top > rect.bottom() {
            break;
        }
        let row = Rect::from_min_max(
            Pos2::new(rect.left(), top),
            Pos2::new(rect.right(), top + line_height),
        );
        if index == 13 {
            ui.painter()
                .rect_filled(row, CornerRadius::ZERO, c.line_highlight);
        }
        ui.painter().text(
            Pos2::new(
                row.left() + theme.sizes.line_number_col - theme.space.s14,
                row.center().y,
            ),
            Align2::RIGHT_CENTER,
            (index + 1).to_string(),
            mono.clone(),
            c.line_number,
        );
        let mark = if matches!(index, 3 | 6 | 7) {
            Some(c.ok)
        } else if index == 13 {
            Some(c.warn)
        } else {
            None
        };
        if let Some(mark) = mark {
            ui.painter().rect_filled(
                Rect::from_min_size(
                    Pos2::new(row.left() + theme.sizes.line_number_col, row.top()),
                    vec2(theme.sizes.gutter, row.height()),
                ),
                CornerRadius::ZERO,
                mark,
            );
        }
        let mut x = row.left() + theme.sizes.line_number_col + theme.sizes.gutter + theme.space.s12;
        for (color, text) in parts {
            let galley = ui
                .painter()
                .layout_no_wrap((*text).to_owned(), mono.clone(), *color);
            ui.painter().galley(
                Pos2::new(x, row.center().y - galley.size().y / 2.0),
                galley,
                *color,
            );
            x += ui
                .painter()
                .layout_no_wrap((*text).to_owned(), mono.clone(), *color)
                .size()
                .x;
        }
    }
}

fn show_editor_slot(
    ui: &mut Ui,
    theme: &Theme,
    rect: Rect,
    project_root: Option<&Path>,
    open_files: &[PathBuf],
    active_file: Option<&Path>,
    sample_mode: bool,
) {
    let c = theme.colors;
    ui.painter().rect_filled(rect, CornerRadius::ZERO, c.bg);
    let tabs = Rect::from_min_max(
        rect.min,
        Pos2::new(rect.right(), rect.top() + theme.sizes.tab_bar),
    );
    editor_tabs(ui, theme, tabs, open_files, active_file, sample_mode);
    let crumbs = Rect::from_min_max(
        Pos2::new(rect.left(), tabs.bottom()),
        Pos2::new(rect.right(), tabs.bottom() + theme.sizes.breadcrumb),
    );
    ui.painter().hline(
        crumbs.x_range(),
        crumbs.bottom() - 0.5,
        Stroke::new(1.0, c.hover),
    );
    if let Some(path) = active_file {
        ui.painter().text(
            Pos2::new(crumbs.left() + theme.space.s16, crumbs.center().y),
            Align2::LEFT_CENTER,
            breadcrumb(project_root, path),
            font_regular(theme.text.meta),
            c.text_muted,
        );
        let body = Rect::from_min_max(Pos2::new(rect.left(), crumbs.bottom()), rect.max);
        if sample_mode && file_name(path) == "page.tsx" {
            sample_editor(ui, theme, body);
        } else {
            ui.painter().text(
                body.center(),
                Align2::CENTER_CENTER,
                format!("Editor slot\n{}", path.display()),
                font_regular(theme.text.dense),
                c.text_muted,
            );
        }
    } else {
        let body = Rect::from_min_max(Pos2::new(rect.left(), crumbs.bottom()), rect.max);
        ui.painter().text(
            body.center() - vec2(0.0, theme.text.base),
            Align2::CENTER_CENTER,
            "Open a file from the Explorer",
            font_regular(theme.text.dense),
            c.text_muted,
        );
        ui.painter().text(
            body.center() + vec2(0.0, theme.text.base),
            Align2::CENTER_CENTER,
            "Ctrl+N new file",
            font_regular(theme.text.small),
            c.text_disabled,
        );
    }
}
