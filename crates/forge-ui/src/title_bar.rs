//! The 40 px title bar: logo, app switch, project menu (`design/canvases/Main.dc.html`).

use std::sync::Arc;

use egui::{
    CornerRadius, CursorIcon, Frame, Galley, Margin, Panel, Rect, Role, Sense, Stroke, StrokeKind,
    Ui, WidgetInfo, pos2, vec2,
};

use crate::copy;
use crate::icons::{self, Icon};
use crate::project_menu;
use crate::shell::AppKind;
use crate::theme::{Theme, font_regular, font_semibold};

/// Icon size in the app switch and the project chevron.
const ICON: f32 = 13.0;
/// Logo size.
const LOGO: f32 = 20.0;

/// Where the title bar's interactive parts ended up this frame.
#[derive(Clone, Copy, Debug)]
pub struct TitleBarOutput {
    /// The whole bar.
    pub rect: Rect,
    /// One rect per app switch item, in `AppKind::ALL` order.
    pub app_rects: [Rect; 3],
    /// The "No project" button.
    pub project_button: Rect,
}

fn app_icon(kind: AppKind) -> Icon {
    match kind {
        AppKind::Code => icons::CODE,
        AppKind::Seo => icons::SEO,
        AppKind::Automations => icons::AUTOMATIONS,
    }
}

fn text(ui: &Ui, s: &str, font: egui::FontId, color: egui::Color32) -> Arc<Galley> {
    ui.painter().layout_no_wrap(s.to_owned(), font, color)
}

/// Show the title bar and let the user switch the active app.
pub fn title_bar(ui: &mut Ui, theme: &Theme, app: &mut AppKind) -> TitleBarOutput {
    let c = theme.colors;
    let frame = Frame::new()
        .fill(c.panel)
        .inner_margin(Margin::symmetric(theme.space.s10 as i8, 0));
    let mut app_rects = [Rect::NOTHING; 3];
    let mut project_button = Rect::NOTHING;
    let response = Panel::top("forge_title_bar")
        .exact_size(theme.sizes.title_bar)
        .show_separator_line(false)
        .frame(frame)
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = theme.space.s8;
                let (logo, _) = ui.allocate_exact_size(vec2(LOGO, LOGO), Sense::hover());
                icons::LOGO.paint(ui, logo, c.text_strong);
                app_rects = app_switch(ui, theme, app);
                project_button = project_button_ui(ui, theme);
            });
        });
    let rect = response.response.rect;
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, c.border),
    );
    TitleBarOutput {
        rect,
        app_rects,
        project_button,
    }
}

/// The `Code | SEO | Automations` segmented control.
fn app_switch(ui: &mut Ui, theme: &Theme, app: &mut AppKind) -> [Rect; 3] {
    let c = theme.colors;
    let t = theme.text;
    let pad_x = theme.space.s10;
    let gap = 5.0;
    let frame = 1.0 + theme.space.s2; // border + padding
    let item_h = (t.small * t.line + 2.0 * 3.0).round();

    let widths = AppKind::ALL.map(|kind| {
        let g = text(ui, kind.label(), font_regular(t.small), c.text_muted);
        2.0 * pad_x + ICON + gap + g.size().x
    });
    let total = vec2(
        widths.iter().sum::<f32>() + 2.0 * frame,
        item_h + 2.0 * frame,
    );
    let (outer, _) = ui.allocate_exact_size(total, Sense::hover());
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
        let resp = ui
            .interact(rect, ui.scope_id().with(("app_switch", i)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, *app == kind, kind.label()));
        if resp.clicked() {
            *app = kind;
        }
        let active = *app == kind;
        let fg = if active {
            c.text_strong
        } else if resp.hovered() {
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
        let g = text(ui, kind.label(), font_regular(t.small), fg);
        let pos = pos2(icon_rect.right() + gap, rect.center().y - g.size().y / 2.0);
        ui.painter().galley(pos, g, fg);
    }
    rects
}

/// The borderless "No project" button with its chevron, and the popup under it.
fn project_button_ui(ui: &mut Ui, theme: &Theme) -> Rect {
    let c = theme.colors;
    let pad_x = 11.0;
    let gap = theme.space.s6;
    let g = text(
        ui,
        copy::PROJECT_NONE,
        font_semibold(theme.text.dense),
        c.text,
    );
    let width = pad_x + g.size().x + gap + ICON + pad_x;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, theme.sizes.button), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, copy::PROJECT_NONE));
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if resp.hovered() || project_menu::is_open(&resp) {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme.radii.r7), c.hover_strong);
    }
    let pos = pos2(rect.left() + pad_x, rect.center().y - g.size().y / 2.0);
    let right = pos.x + g.size().x;
    ui.painter().galley(pos, g, c.text);
    let chevron = Rect::from_min_size(
        pos2(right + gap, rect.center().y - ICON / 2.0),
        vec2(ICON, ICON),
    );
    icons::CHEVRON_DOWN.paint(ui, chevron, c.text);
    project_menu::show(&resp, theme);
    rect
}
