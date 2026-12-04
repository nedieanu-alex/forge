//! The merged 40 px frameless title bar (`design/canvases/Main.dc.html`).

use std::sync::Arc;

use egui::{
    Color32, CornerRadius, CursorIcon, Frame, Galley, Margin, Panel, Rect, Sense, Stroke,
    StrokeKind, Ui, ViewportCommand, pos2, vec2,
};

use forge_core::ui_drive::UiRegion;

use crate::browser::BrowserTabSegment;
use crate::copy;
use crate::drive::{AgentControl, agent_region, view_only};
use crate::icons::{self, Icon};
use crate::ide::LayoutMode;
use crate::ide::dev::DevButtonState;
use crate::project_menu;
use crate::shell::AppKind;
use crate::theme::{Theme, font_medium, font_regular, font_semibold};

const ICON: f32 = 13.0;
const LARGE_ICON: f32 = 16.0;
const LOGO: f32 = 20.0;
const SEARCH_HEIGHT: f32 = 26.0;
const CHIP_HEIGHT: f32 = 24.0;
const AGENTIC_MODE_WIDTH: f32 = 61.0;
const IDE_MODE_WIDTH: f32 = 39.0;

/// The running-agents chip copy, with correct English number agreement.
pub fn agent_count_label(count: usize) -> String {
    if count == 1 {
        "1 agent running".to_owned()
    } else {
        format!("{count} agents running")
    }
}

pub struct TitleBarInput<'a> {
    pub app: &'a mut AppKind,
    pub project_name: Option<&'a str>,
    pub recent_projects: &'a [crate::project_menu::RecentProject],
    pub branch: Option<&'a str>,
    pub agents_running: usize,
    pub left_visible: &'a mut bool,
    pub bottom_visible: &'a mut bool,
    pub right_visible: &'a mut bool,
    pub mode: &'a mut LayoutMode,
    pub dev_state: DevButtonState,
    pub browser_open: bool,
    pub browser_counts: (usize, usize),
    pub browser_segment: &'a mut BrowserTabSegment,
}

/// Where the title bar's interactive parts ended up this frame.
#[derive(Clone, Copy, Debug)]
pub struct TitleBarOutput {
    pub rect: Rect,
    /// One rect per app switch item, in `AppKind::ALL` order.
    pub app_rects: [Rect; 3],
    pub project_button: Rect,
    pub branch_chip: Rect,
    pub mode_rects: [Rect; 2],
    pub search: Rect,
    pub agents_chip: Rect,
    pub browser: Rect,
    pub browser_clicked: bool,
    /// The branch chip was clicked: open source control.
    pub branch_clicked: bool,
    pub browser_segment_rects: [Rect; 2],
    pub layout_rects: [Rect; 3],
    pub dev_button: Rect,
    pub dev_clicked: bool,
    pub settings: Rect,
    /// Minimise, maximise and close in that order.
    pub window_buttons: [Rect; 3],
    /// Rects of enabled controls. Hit-test code treats every other part of the bar as drag space.
    pub control_rects: [Rect; 16],
}

fn app_icon(kind: AppKind) -> Icon {
    match kind {
        AppKind::Code => icons::CODE,
        AppKind::Seo => icons::SEO,
        AppKind::Automations => icons::AUTOMATIONS,
    }
}

fn app_agent_id(kind: AppKind) -> &'static str {
    match kind {
        AppKind::Code => "title.app.code",
        AppKind::Seo => "title.app.seo",
        AppKind::Automations => "title.app.automations",
    }
}

fn app_reason(kind: AppKind) -> &'static str {
    match kind {
        AppKind::Code => "",
        AppKind::Seo => "arrives in M11",
        AppKind::Automations => "arrives in M12",
    }
}

fn text(ui: &Ui, s: &str, font: egui::FontId, color: Color32) -> Arc<Galley> {
    ui.painter().layout_no_wrap(s.to_owned(), font, color)
}

fn fit_text(ui: &Ui, s: &str, font: egui::FontId, color: Color32, max_width: f32) -> Arc<Galley> {
    let full = text(ui, s, font.clone(), color);
    if full.size().x <= max_width {
        return full;
    }
    let ellipsis = text(ui, "…", font.clone(), color);
    if ellipsis.size().x > max_width {
        return text(ui, "", font, color);
    }
    let mut best = "";
    for (index, ch) in s.char_indices() {
        let end = index + ch.len_utf8();
        let candidate = &s[..end];
        let width = text(ui, candidate, font.clone(), color).size().x + ellipsis.size().x;
        if width <= max_width {
            best = candidate;
        } else {
            break;
        }
    }
    text(ui, &format!("{best}…"), font, color)
}

fn galley_at(ui: &Ui, rect: Rect, x: f32, g: Arc<Galley>, color: Color32) {
    let y = rect.center().y - g.size().y / 2.0;
    ui.painter().galley(pos2(x, y), g, color);
}

fn line(ui: &Ui, a: egui::Pos2, b: egui::Pos2, color: Color32) {
    ui.painter().line_segment([a, b], Stroke::new(1.4, color));
}

fn draw_branch_icon(ui: &Ui, rect: Rect, color: Color32) {
    let c = vec2(rect.width(), rect.height());
    let p = rect.min;
    for center in [
        pos2(p.x + c.x * 0.25, p.y + c.y * 0.25),
        pos2(p.x + c.x * 0.25, p.y + c.y * 0.78),
        pos2(p.x + c.x * 0.75, p.y + c.y * 0.28),
    ] {
        ui.painter()
            .circle_stroke(center, c.x * 0.14, Stroke::new(1.2, color));
    }
    line(
        ui,
        pos2(p.x + c.x * 0.25, p.y + c.y * 0.38),
        pos2(p.x + c.x * 0.25, p.y + c.y * 0.64),
        color,
    );
    line(
        ui,
        pos2(p.x + c.x * 0.33, p.y + c.y * 0.54),
        pos2(p.x + c.x * 0.66, p.y + c.y * 0.35),
        color,
    );
}

fn draw_search_icon(ui: &Ui, rect: Rect, color: Color32) {
    ui.painter().circle_stroke(
        rect.center() - vec2(1.5, 1.5),
        rect.width() * 0.27,
        Stroke::new(1.4, color),
    );
    line(
        ui,
        rect.center() + vec2(1.2, 1.2),
        rect.right_bottom() - vec2(2.0, 2.0),
        color,
    );
}

fn draw_browser_icon(ui: &Ui, rect: Rect, color: Color32) {
    ui.painter()
        .circle_stroke(rect.center(), rect.width() * 0.39, Stroke::new(1.3, color));
    ui.painter().line_segment(
        [
            pos2(rect.left() + 2.0, rect.center().y),
            pos2(rect.right() - 2.0, rect.center().y),
        ],
        Stroke::new(1.1, color),
    );
    ui.painter().line_segment(
        [
            pos2(rect.center().x, rect.top() + 2.0),
            pos2(rect.center().x, rect.bottom() - 2.0),
        ],
        Stroke::new(1.1, color),
    );
}

fn draw_layout_icon(ui: &Ui, rect: Rect, color: Color32, kind: usize) {
    let inset = 2.0;
    let r = rect.shrink(inset);
    ui.painter().rect_stroke(
        r,
        CornerRadius::same(2),
        Stroke::new(1.2, color),
        StrokeKind::Inside,
    );
    match kind {
        0 => ui.painter().vline(
            r.left() + r.width() / 3.0,
            r.y_range(),
            Stroke::new(1.1, color),
        ),
        1 => ui.painter().hline(
            r.x_range(),
            r.bottom() - r.height() / 3.0,
            Stroke::new(1.1, color),
        ),
        _ => ui.painter().vline(
            r.right() - r.width() / 3.0,
            r.y_range(),
            Stroke::new(1.1, color),
        ),
    };
}

fn draw_settings_icon(ui: &Ui, rect: Rect, color: Color32) {
    let center = rect.center();
    ui.painter()
        .circle_stroke(center, 3.0, Stroke::new(1.3, color));
    for i in 0..8 {
        let angle = i as f32 * std::f32::consts::TAU / 8.0;
        let d = vec2(angle.cos(), angle.sin());
        line(ui, center + d * 5.0, center + d * 6.6, color);
    }
}

fn draw_window_icon(ui: &Ui, rect: Rect, color: Color32, kind: usize, maximized: bool) {
    let c = rect.center();
    match kind {
        0 => line(ui, c - vec2(4.0, 0.0), c + vec2(4.0, 0.0), color),
        1 if maximized => {
            let a = Rect::from_center_size(c - vec2(1.5, -1.5), vec2(7.0, 7.0));
            let b = Rect::from_center_size(c + vec2(1.5, -1.5), vec2(7.0, 7.0));
            ui.painter().rect_stroke(
                b,
                CornerRadius::ZERO,
                Stroke::new(1.2, color),
                StrokeKind::Inside,
            );
            ui.painter().rect_stroke(
                a,
                CornerRadius::ZERO,
                Stroke::new(1.2, color),
                StrokeKind::Inside,
            );
        }
        1 => {
            let r = Rect::from_center_size(c, vec2(8.0, 8.0));
            ui.painter().rect_stroke(
                r,
                CornerRadius::ZERO,
                Stroke::new(1.2, color),
                StrokeKind::Inside,
            );
        }
        _ => {
            line(ui, c - vec2(4.0, 4.0), c + vec2(4.0, 4.0), color);
            line(ui, c + vec2(-4.0, 4.0), c + vec2(4.0, -4.0), color);
        }
    }
}

fn enabled_icon_button(
    ui: &mut Ui,
    rect: Rect,
    theme: &Theme,
    enabled: bool,
    label: &str,
    paint: impl FnOnce(&Ui, Rect, Color32),
) -> egui::Response {
    let response = ui.interact(rect, ui.scope_id().with(label), Sense::click());
    let color = if !enabled {
        theme.colors.text_disabled
    } else if response.hovered() {
        theme.colors.text_strong
    } else {
        theme.colors.text_muted
    };
    if response.hovered() && enabled {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(theme.radii.r6),
            theme.colors.hover_strong,
        );
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    paint(ui, rect.shrink((rect.width() - LARGE_ICON) / 2.0), color);
    response
}

fn segmented_apps(
    ui: &mut Ui,
    x: f32,
    center_y: f32,
    theme: &Theme,
    app: &mut AppKind,
) -> ([Rect; 3], f32) {
    let c = theme.colors;
    let pad_x = theme.space.s10;
    let gap = 5.0;
    let frame = 1.0 + theme.space.s2;
    let item_h = (theme.text.small * theme.text.line + 6.0).round();
    let mut widths = [0.0; 3];
    for (i, kind) in AppKind::ALL.into_iter().enumerate() {
        let g = text(
            ui,
            kind.label(),
            font_regular(theme.text.small),
            c.text_muted,
        );
        widths[i] = 2.0 * pad_x + ICON + gap + g.size().x;
    }
    let outer_w = widths.iter().sum::<f32>() + 2.0 * frame;
    let outer = Rect::from_min_size(
        pos2(x, center_y - (item_h + 2.0 * frame) / 2.0),
        vec2(outer_w, item_h + 2.0 * frame),
    );
    ui.painter().rect(
        outer,
        CornerRadius::same(theme.radii.r8),
        c.seg_bg,
        Stroke::new(1.0, c.border_strong),
        StrokeKind::Inside,
    );
    let mut rects = [Rect::NOTHING; 3];
    let mut x = outer.left() + frame;
    for (i, kind) in AppKind::ALL.into_iter().enumerate() {
        let rect = Rect::from_min_size(pos2(x, outer.top() + frame), vec2(widths[i], item_h));
        x += widths[i];
        rects[i] = rect;
        let enabled = kind == AppKind::Code;
        let response = ui.interact(rect, ui.scope_id().with(("app_switch", i)), Sense::click());
        if enabled && response.clicked() {
            *app = kind;
        }
        if enabled && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let active = *app == kind;
        AgentControl::switch(app_agent_id(kind), kind.label())
            .selected(active)
            .enabled(enabled, app_reason(kind))
            .attach(ui, &response);
        let fg = if !enabled {
            c.text_disabled
        } else if active {
            c.text_strong
        } else if response.hovered() {
            c.text
        } else {
            c.text_muted
        };
        if active {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(theme.radii.r6), c.border_strong);
        }
        let icon_rect = Rect::from_min_size(
            pos2(rect.left() + pad_x, rect.center().y - ICON / 2.0),
            vec2(ICON, ICON),
        );
        app_icon(kind).paint(ui, icon_rect, fg);
        let g = text(ui, kind.label(), font_regular(theme.text.small), fg);
        galley_at(ui, rect, icon_rect.right() + gap, g, fg);
    }
    (rects, outer_w)
}

fn project_button_ui(
    ui: &mut Ui,
    x: f32,
    center_y: f32,
    theme: &Theme,
    project: Option<&str>,
    recent: &[project_menu::RecentProject],
) -> (Rect, f32) {
    let c = theme.colors;
    let pad_x = 11.0;
    let gap = theme.space.s6;
    let label = project.unwrap_or(copy::PROJECT_NONE);
    let g = text(ui, label, font_semibold(theme.text.dense), c.text);
    let width = pad_x + g.size().x + gap + ICON + pad_x;
    let rect = Rect::from_min_size(
        pos2(x, center_y - theme.sizes.button / 2.0),
        vec2(width, theme.sizes.button),
    );
    let response = ui.interact(rect, ui.scope_id().with("project_button"), Sense::click());
    AgentControl::button("title.project", label).attach(ui, &response);
    if response.hovered() || project_menu::is_open(&response) {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme.radii.r7), c.hover_strong);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let text_right = rect.left() + pad_x + g.size().x;
    galley_at(ui, rect, rect.left() + pad_x, g, c.text);
    let chevron = Rect::from_min_size(
        pos2(text_right + gap, rect.center().y - ICON / 2.0),
        vec2(ICON, ICON),
    );
    icons::CHEVRON_DOWN.paint(ui, chevron, c.text);
    project_menu::show(&response, theme, recent);
    (rect, width)
}

fn branch_chip(
    ui: &mut Ui,
    x: f32,
    center_y: f32,
    theme: &Theme,
    label: &str,
) -> (Rect, f32, bool) {
    let c = theme.colors;
    let pad = 9.0;
    let g = text(ui, label, font_medium(theme.text.chip), c.text_muted);
    let width = pad * 2.0 + ICON + 5.0 + g.size().x;
    let rect = Rect::from_min_size(
        pos2(x, center_y - CHIP_HEIGHT / 2.0),
        vec2(width, CHIP_HEIGHT),
    );
    let response = ui.interact(rect, ui.scope_id().with("branch_chip"), Sense::click());
    AgentControl::button("title.branch", label.trim()).attach(ui, &response);
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme.radii.r6), c.hover_strong);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let icon_rect = Rect::from_min_size(
        pos2(rect.left() + pad, rect.center().y - ICON / 2.0),
        vec2(ICON, ICON),
    );
    draw_branch_icon(ui, icon_rect, c.text_muted);
    galley_at(ui, rect, icon_rect.right() + 5.0, g, c.text_muted);
    (rect, width, response.clicked())
}

fn mode_switch(
    ui: &mut Ui,
    x: f32,
    center_y: f32,
    theme: &Theme,
    mode: &mut LayoutMode,
) -> ([Rect; 2], f32) {
    let c = theme.colors;
    let frame = 1.0 + theme.space.s2;
    let item_h = (theme.text.small * theme.text.line + 6.0).round();
    let widths = [AGENTIC_MODE_WIDTH, IDE_MODE_WIDTH];
    let outer_w = widths.iter().sum::<f32>() + 2.0 * frame;
    let outer = Rect::from_min_size(
        pos2(x, center_y - (item_h + 2.0 * frame) / 2.0),
        vec2(outer_w, item_h + 2.0 * frame),
    );
    ui.painter().rect(
        outer,
        CornerRadius::same(theme.radii.r8),
        c.seg_bg,
        Stroke::new(1.0, c.border_strong),
        StrokeKind::Inside,
    );
    let labels = ["Agentic", "IDE"];
    let mut rects = [Rect::NOTHING; 2];
    let mut x = outer.left() + frame;
    for i in 0..2 {
        let rect = Rect::from_min_size(pos2(x, outer.top() + frame), vec2(widths[i], item_h));
        x += widths[i];
        rects[i] = rect;
        let item_mode = if i == 0 {
            LayoutMode::Agentic
        } else {
            LayoutMode::Ide
        };
        let active = item_mode == *mode;
        let response = ui.interact(rect, ui.scope_id().with(("layout-mode", i)), Sense::click());
        AgentControl::tab(
            if i == 0 {
                "title.mode.agentic"
            } else {
                "title.mode.ide"
            },
            labels[i],
        )
        .selected(active)
        .attach(ui, &response);
        let fg = if active { c.text_strong } else { c.text_muted };
        if active {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(theme.radii.r6), c.border_strong);
        } else if response.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(theme.radii.r6), c.hover);
        }
        if response.clicked() {
            *mode = item_mode;
        }
        let g = text(ui, labels[i], font_regular(theme.text.small), fg);
        galley_at(ui, rect, rect.center().x - g.size().x / 2.0, g, fg);
    }
    (rects, outer_w)
}

fn browser_chip(ui: &mut Ui, right_edge: f32, center_y: f32, theme: &Theme) -> (Rect, f32) {
    let c = theme.colors;
    let label = "Agent browser";
    let g = text(ui, label, font_medium(theme.text.dense), c.text_2);
    let width = g.size().x + theme.space.s16;
    let rect = Rect::from_min_size(
        pos2(right_edge - width, center_y - CHIP_HEIGHT / 2.0),
        vec2(width, CHIP_HEIGHT),
    );
    ui.painter().rect(
        rect,
        CornerRadius::same(theme.radii.r6),
        c.surface,
        Stroke::new(1.0, c.border_strong),
        StrokeKind::Inside,
    );
    galley_at(ui, rect, rect.left() + theme.space.s8, g, c.text_2);
    (rect, width)
}

fn browser_segmented(
    ui: &mut Ui,
    right_edge: f32,
    center_y: f32,
    theme: &Theme,
    counts: (usize, usize),
    segment: &mut BrowserTabSegment,
) -> ([Rect; 2], f32) {
    let c = theme.colors;
    let frame = 1.0 + theme.space.s2;
    let item_h = (theme.text.small * theme.text.line + 6.0).round();
    let labels = [
        format!("Agent tabs · {}", counts.0),
        format!("My tabs · {}", counts.1),
    ];
    let mut widths = [0.0; 2];
    for (i, label) in labels.iter().enumerate() {
        let g = text(ui, label, font_regular(theme.text.small), c.text_muted);
        widths[i] = g.size().x + theme.space.s16;
    }
    let outer_w = widths.iter().sum::<f32>() + 2.0 * frame;
    let outer = Rect::from_min_size(
        pos2(
            right_edge - outer_w,
            center_y - (item_h + 2.0 * frame) / 2.0,
        ),
        vec2(outer_w, item_h + 2.0 * frame),
    );
    ui.painter().rect(
        outer,
        CornerRadius::same(theme.radii.r9),
        c.surface,
        Stroke::new(1.0, c.border_strong),
        StrokeKind::Inside,
    );
    let mut rects = [Rect::NOTHING; 2];
    let mut x = outer.left() + frame;
    for i in 0..2 {
        let rect = Rect::from_min_size(pos2(x, outer.top() + frame), vec2(widths[i], item_h));
        x += widths[i];
        rects[i] = rect;
        let item = if i == 0 {
            BrowserTabSegment::Agent
        } else {
            BrowserTabSegment::User
        };
        let active = *segment == item;
        let response = ui.interact(
            rect,
            ui.scope_id().with(("browser-segment", i)),
            Sense::click(),
        );
        if response.clicked() {
            *segment = item;
        }
        AgentControl::tab(
            if i == 0 {
                "title.browser.agent"
            } else {
                "title.browser.mine"
            },
            labels[i].as_str(),
        )
        .selected(*segment == item)
        .attach(ui, &response);
        if active {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(theme.radii.r6), c.border_strong);
        } else if response.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(theme.radii.r6), c.hover);
        }
        let fg = if active { c.text_strong } else { c.text_muted };
        let g = text(ui, &labels[i], font_regular(theme.text.small), fg);
        galley_at(ui, rect, rect.left() + theme.space.s8, g, fg);
    }
    (rects, outer_w)
}

/// Show the title bar and handle frameless-window drag, maximise and window controls.
pub fn title_bar(ui: &mut Ui, theme: &Theme, input: &mut TitleBarInput<'_>) -> TitleBarOutput {
    let c = theme.colors;
    let frame = Frame::new().fill(c.panel).inner_margin(Margin::ZERO);
    let mut out = TitleBarOutput {
        rect: Rect::NOTHING,
        app_rects: [Rect::NOTHING; 3],
        project_button: Rect::NOTHING,
        branch_chip: Rect::NOTHING,
        mode_rects: [Rect::NOTHING; 2],
        search: Rect::NOTHING,
        agents_chip: Rect::NOTHING,
        browser: Rect::NOTHING,
        browser_clicked: false,
        branch_clicked: false,
        browser_segment_rects: [Rect::NOTHING; 2],
        layout_rects: [Rect::NOTHING; 3],
        dev_button: Rect::NOTHING,
        dev_clicked: false,
        settings: Rect::NOTHING,
        window_buttons: [Rect::NOTHING; 3],
        control_rects: [Rect::NOTHING; 16],
    };
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    Panel::top("forge_title_bar")
        .exact_size(theme.sizes.title_bar)
        .show_separator_line(false)
        .frame(frame)
        .show(ui, |ui| {
            let bar = ui.max_rect();
            out.rect = bar;
            // Registered before the controls so a control on top wins the click. Empty bar space
            // starts an OS drag; double-click toggles maximise.
            let drag = ui.interact(
                bar,
                ui.scope_id().with("title_bar_drag"),
                Sense::click_and_drag(),
            );
            if drag.drag_started() {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            }
            if drag.double_clicked() {
                ui.ctx()
                    .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            }
            agent_region(ui, UiRegion::TitleBar);
            view_only(ui, &drag, "Title bar drag area");

            #[cfg(target_os = "macos")]
            let mut x = bar.left() + 78.0;
            #[cfg(not(target_os = "macos"))]
            let mut x = bar.left() + theme.space.s10;
            let center_y = bar.center().y;
            let logo_rect = Rect::from_min_size(pos2(x, center_y - LOGO / 2.0), vec2(LOGO, LOGO));
            icons::LOGO.paint(ui, logo_rect, c.text_strong);
            x += LOGO + theme.space.s8;
            let (apps, used) = segmented_apps(ui, x, center_y, theme, input.app);
            out.app_rects = apps;
            x += used + theme.space.s8;
            let (project, used) = project_button_ui(
                ui,
                x,
                center_y,
                theme,
                input.project_name,
                input.recent_projects,
            );
            out.project_button = project;
            x += used + theme.space.s8;
            if let Some(branch) = input.branch {
                let label = format!(" {branch}");
                let (rect, used, clicked) = branch_chip(ui, x, center_y, theme, &label);
                out.branch_chip = rect;
                out.branch_clicked = clicked;
                x += used + theme.space.s8;
            }
            let (modes, used) = mode_switch(ui, x, center_y, theme, input.mode);
            out.mode_rects = modes;
            x += used + theme.space.s8;

            // Right side: OS controls occupy three fixed 46 px boxes, then the canvas icon row.
            let mut right = bar.right();
            for kind in (0..3).rev() {
                right -= theme.sizes.title_btn_w;
                let rect = Rect::from_min_size(
                    pos2(right, bar.top()),
                    vec2(theme.sizes.title_btn_w, bar.height()),
                );
                out.window_buttons[kind] = rect;
                let response = ui.interact(
                    rect,
                    ui.scope_id().with(("window_button", kind)),
                    Sense::click(),
                );
                let (window_id, window_label) = match kind {
                    0 => ("title.window.min", "Minimise"),
                    1 if maximized => ("title.window.max", "Restore"),
                    1 => ("title.window.max", "Maximise"),
                    _ => ("title.window.close", "Close"),
                };
                AgentControl::button(window_id, window_label)
                    .protected()
                    .attach(ui, &response);
                if response.hovered() {
                    let fill = if kind == 2 { c.error } else { c.hover_strong };
                    let tint = if kind == 2 {
                        c.primary_text
                    } else {
                        c.text_strong
                    };
                    ui.painter().rect_filled(rect, CornerRadius::ZERO, fill);
                    draw_window_icon(ui, rect, tint, kind, maximized);
                } else {
                    draw_window_icon(ui, rect, c.text_muted, kind, maximized);
                }
                if response.clicked() {
                    match kind {
                        0 => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
                        1 => ui
                            .ctx()
                            .send_viewport_cmd(ViewportCommand::Maximized(!maximized)),
                        _ => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
                    }
                }
            }

            right -= theme.space.s8;
            let button = vec2(theme.sizes.small_btn, theme.sizes.small_btn);
            right -= button.x;
            out.settings = Rect::from_min_size(pos2(right, center_y - button.y / 2.0), button);
            let settings_response = enabled_icon_button(
                ui,
                out.settings,
                theme,
                false,
                "Settings",
                draw_settings_icon,
            );
            AgentControl::button("title.settings", "Settings")
                .disabled("arrives in M8")
                .attach(ui, &settings_response);
            for i in (0..3).rev() {
                right -= button.x + theme.space.s4;
                out.layout_rects[i] =
                    Rect::from_min_size(pos2(right, center_y - button.y / 2.0), button);
                let enabled = true;
                let rect = out.layout_rects[i];
                let response = enabled_icon_button(
                    ui,
                    rect,
                    theme,
                    enabled,
                    match i {
                        0 => "left sidebar",
                        1 => "bottom panel",
                        _ => "right panel",
                    },
                    |ui, r, color| draw_layout_icon(ui, r, color, i),
                );
                if response.clicked() && enabled {
                    if i == 0 {
                        *input.left_visible = !*input.left_visible;
                    }
                    if i == 1 {
                        *input.bottom_visible = !*input.bottom_visible;
                    }
                    if i == 2 {
                        *input.right_visible = !*input.right_visible;
                    }
                }
                let (layout_id, layout_label, visible) = match i {
                    0 => ("title.layout.left", "Left sidebar", *input.left_visible),
                    1 => ("title.layout.bottom", "Bottom panel", *input.bottom_visible),
                    _ => ("title.layout.right", "Right panel", *input.right_visible),
                };
                AgentControl::button(layout_id, layout_label)
                    .selected(visible)
                    .attach(ui, &response);
            }
            if *input.mode == LayoutMode::Ide && *input.app == AppKind::Code {
                let label = input.dev_state.label();
                let font = font_regular(theme.text.meta);
                let galley = text(ui, label, font.clone(), c.text_2);
                let width = galley.size().x + theme.space.s18;
                right -= width;
                let rect = Rect::from_min_size(
                    pos2(right, center_y - theme.sizes.small_btn / 2.0),
                    vec2(width, theme.sizes.small_btn),
                );
                out.dev_button = rect;
                let response = ui.interact(
                    rect,
                    ui.scope_id().with("dev-server-button"),
                    Sense::click(),
                );
                AgentControl::button("title.dev", label).attach(ui, &response);
                let fill = if response.hovered() {
                    c.hover_strong
                } else {
                    c.surface
                };
                ui.painter().rect(
                    rect,
                    CornerRadius::same(theme.radii.r6),
                    fill,
                    Stroke::new(1.0, c.border_strong),
                    StrokeKind::Inside,
                );
                let colour = match input.dev_state {
                    DevButtonState::Running => c.error,
                    DevButtonState::Starting => c.warn,
                    DevButtonState::Exited | DevButtonState::Failed => c.warn,
                    DevButtonState::Idle => c.ok,
                };
                ui.painter().circle_filled(
                    pos2(rect.left() + theme.space.s8, rect.center().y),
                    3.0,
                    colour,
                );
                galley_at(
                    ui,
                    rect,
                    rect.left() + theme.space.s12 + 2.0,
                    galley,
                    c.text_2,
                );
                if response.clicked() {
                    out.dev_clicked = true;
                }
                right -= theme.space.s8;
            }

            right -= button.x + theme.space.s4;
            out.browser = Rect::from_min_size(pos2(right, center_y - button.y / 2.0), button);
            if input.browser_open {
                ui.painter().rect_filled(
                    out.browser,
                    CornerRadius::same(theme.radii.r7),
                    c.border_strong,
                );
            }
            let browser_response = enabled_icon_button(
                ui,
                out.browser,
                theme,
                true,
                "Agent browser",
                draw_browser_icon,
            );
            if browser_response.clicked() {
                out.browser_clicked = true;
            }
            AgentControl::button("title.browser", "Agent browser")
                .selected(input.browser_open)
                .attach(ui, &browser_response);
            right -= theme.space.s8;

            if input.browser_open {
                let (segments, used) = browser_segmented(
                    ui,
                    right,
                    center_y,
                    theme,
                    input.browser_counts,
                    input.browser_segment,
                );
                out.browser_segment_rects = segments;
                right -= used + theme.space.s8;
                let (_, chip_width) = browser_chip(ui, right, center_y, theme);
                right -= chip_width + theme.space.s8;
            }

            let mut show_agents = false;
            let mut agents_width = 0.0;
            if input.agents_running > 0 {
                let label = agent_count_label(input.agents_running);
                let g = text(ui, &label, font_medium(theme.text.chip), c.text_muted);
                agents_width = 16.0 + theme.sizes.chip_dot_small + 5.0 + g.size().x;
                let centre_without_agents = right - x;
                show_agents = !input.browser_open
                    || centre_without_agents - agents_width - theme.space.s8 >= 300.0;
            }
            if show_agents {
                let label = agent_count_label(input.agents_running);
                let g = text(ui, &label, font_medium(theme.text.chip), c.text_muted);
                let width = agents_width;
                right -= width;
                let rect = Rect::from_min_size(
                    pos2(right, center_y - CHIP_HEIGHT / 2.0),
                    vec2(width, CHIP_HEIGHT),
                );
                out.agents_chip = rect;
                let chip_response =
                    ui.interact(rect, ui.scope_id().with("agents-chip"), Sense::hover());
                AgentControl::button("title.agents", label.as_str())
                    .disabled("status only, nothing to click")
                    .attach(ui, &chip_response);
                ui.painter().rect(
                    rect,
                    CornerRadius::same(theme.radii.r6),
                    c.surface,
                    Stroke::new(1.0, c.border),
                    StrokeKind::Inside,
                );
                ui.painter().circle_filled(
                    pos2(rect.left() + 8.0, rect.center().y),
                    theme.sizes.chip_dot_small / 2.0,
                    c.ok,
                );
                galley_at(
                    ui,
                    rect,
                    rect.left() + 13.0 + theme.sizes.chip_dot_small / 2.0,
                    g,
                    c.text_muted,
                );
                right -= theme.space.s8;
            }

            // Centered search box in whatever room remains. Browser chrome takes priority:
            // hide the lower-priority agents chip first, then shrink, truncate, or hide search.
            let left_edge = x;
            let right_edge = right;
            let available = right_edge - left_edge - theme.space.s18;
            if available >= 200.0 {
                let width = 420.0_f32.min(available);
                let center = (left_edge + right_edge) / 2.0;
                out.search =
                    Rect::from_center_size(pos2(center, center_y), vec2(width, SEARCH_HEIGHT));
                let search_response =
                    ui.interact(out.search, ui.scope_id().with("search-box"), Sense::hover());
                AgentControl::button("title.search", "Search (Ctrl+K)")
                    .disabled("arrives in S5")
                    .attach(ui, &search_response);
                ui.painter().rect(
                    out.search,
                    CornerRadius::same(theme.radii.r7),
                    c.surface,
                    Stroke::new(1.0, c.border_strong),
                    StrokeKind::Inside,
                );
                let search_icon = Rect::from_min_size(
                    pos2(out.search.left() + 9.0, center_y - ICON / 2.0),
                    vec2(ICON, ICON),
                );
                draw_search_icon(ui, search_icon, c.text_disabled);
                let key = text(
                    ui,
                    "Ctrl+K",
                    font_regular(theme.text.micro),
                    c.text_disabled,
                );
                let show_key = width >= 280.0;
                let key_room = if show_key {
                    key.size().x + theme.space.s10 + 10.0
                } else {
                    10.0
                };
                let label_x = search_icon.right() + 7.0;
                let label_width = (out.search.right() - key_room - label_x).max(0.0);
                let sg = fit_text(
                    ui,
                    "Search files, run commands…",
                    font_regular(theme.text.small),
                    c.text_disabled,
                    label_width,
                );
                galley_at(ui, out.search, label_x, sg, c.text_disabled);
                if show_key {
                    galley_at(
                        ui,
                        out.search,
                        out.search.right() - key.size().x - 10.0,
                        key,
                        c.text_disabled,
                    );
                }
            }

            out.control_rects = [
                out.app_rects[0],
                out.app_rects[1],
                out.app_rects[2],
                out.project_button,
                out.branch_chip,
                out.mode_rects[0],
                out.mode_rects[1],
                out.search,
                out.dev_button,
                out.browser,
                out.layout_rects[0],
                out.layout_rects[1],
                out.layout_rects[2],
                out.settings,
                out.browser_segment_rects[0],
                out.browser_segment_rects[1],
            ];
        });
    ui.painter().hline(
        out.rect.x_range(),
        out.rect.bottom() - 0.5,
        Stroke::new(1.0, c.border),
    );
    out
}
