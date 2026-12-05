use egui::{CornerRadius, CursorIcon, Sense, Stroke, StrokeKind, Ui, vec2};
use forge_core::browser::Control;

use super::toolbar::display_url;
use super::{BrowserAction, BrowserOutput, BrowserPane, BrowserTabSegment};
use crate::drive::AgentControl;
use crate::theme::{Theme, font_regular};

pub fn tab_label<'a>(title: &'a str, url: &'a str) -> &'a str {
    if !title.is_empty() && !title.starts_with("about:blank") {
        return title;
    }
    match display_url(url) {
        "" => "New tab",
        shown => shown,
    }
}

fn fit_label(
    ui: &Ui,
    label: &str,
    font: egui::FontId,
    color: egui::Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), color);
    if galley.size().x <= max_width {
        return galley;
    }
    let mut end = label.len();
    while end > 0 {
        end = label[..end]
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0);
        let candidate = format!("{}…", &label[..end]);
        let galley = ui.painter().layout_no_wrap(candidate, font.clone(), color);
        if galley.size().x <= max_width {
            return galley;
        }
    }
    ui.painter().layout_no_wrap("…".to_owned(), font, color)
}

/// Draw the canvas tab strip. Every tab has "×", an agent's included, in every control state.
pub fn show_tab_strip(ui: &mut Ui, theme: &Theme, pane: &mut BrowserPane, out: &mut BrowserOutput) {
    let c = theme.colors;
    ui.spacing_mut().item_spacing.x = theme.space.s4;
    ui.add_space(theme.space.s12);
    let _ = pane.selected_tab();
    let tabs = pane.segment_tabs().into_iter().cloned().collect::<Vec<_>>();
    for tab in tabs {
        let active = pane.selected == Some(tab.id);
        let label = tab_label(&tab.title, &tab.url).to_owned();
        let close_reserve = theme.sizes.sidebar_action + theme.space.s8;
        let measure =
            ui.painter()
                .layout_no_wrap(label.clone(), font_regular(theme.text.dense), c.text);
        let width = (measure.size().x
            + theme.space.s14 * 2.0
            + theme.sizes.chip_dot_large
            + theme.space.s8
            + close_reserve)
            .min(theme.sizes.sidebar);
        let rect = egui::Rect::from_min_size(ui.cursor().min, vec2(width, theme.sizes.tab_bar));
        let response = ui.interact(
            rect,
            ui.scope_id().with(("browser_tab", tab.id)),
            Sense::click(),
        );
        AgentControl::tab(format!("browser.tab:{}", tab.id.0), label.as_str())
            .selected(active)
            .attach(ui, &response);
        if response.clicked() {
            pane.selected = Some(tab.id);
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let fill = if active { c.hover } else { c.panel };
        if active {
            ui.painter().rect(
                rect,
                CornerRadius {
                    nw: theme.radii.r9,
                    ne: theme.radii.r9,
                    sw: 0,
                    se: 0,
                },
                fill,
                Stroke::new(1.0, c.border_strong),
                StrokeKind::Inside,
            );
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(rect.left(), rect.bottom() - 1.0),
                    rect.right_bottom(),
                ),
                0.0,
                c.hover,
            );
        }
        let dot_color = match tab.control {
            Control::Agent => c.error,
            Control::Paused => c.warn,
            Control::User => c.text_muted,
            Control::Stopped => c.dot_idle,
        };
        ui.painter().circle_filled(
            egui::pos2(rect.left() + theme.space.s14, rect.center().y),
            theme.sizes.chip_dot_large / 2.0,
            dot_color,
        );
        let font = font_regular(theme.text.dense);
        let color = if active { c.text } else { c.text_muted };
        let max_text = rect.width() - theme.space.s22 * 2.0 - close_reserve;
        let galley = fit_label(ui, &label, font, color, max_text.max(0.0));
        let x = rect.left() + theme.space.s14 + theme.sizes.chip_dot_large + theme.space.s8;
        let y = rect.center().y - galley.size().y / 2.0;
        ui.painter().galley(egui::pos2(x, y), galley, color);
        let close_size = theme.sizes.sidebar_action;
        let close_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - theme.space.s14, rect.center().y),
            vec2(close_size, close_size),
        );
        let close = ui.interact(
            close_rect,
            ui.scope_id().with(("browser_close_tab", tab.id)),
            Sense::click(),
        );
        AgentControl::button(format!("browser.tab.close:{}", tab.id.0), "Close tab")
            .protected()
            .attach(ui, &close);
        if close.hovered() {
            ui.painter().rect_filled(
                close_rect,
                CornerRadius::same(theme.radii.r6),
                c.hover_strong,
            );
        }
        ui.painter().text(
            close_rect.center(),
            egui::Align2::CENTER_CENTER,
            "×",
            font_regular(theme.text.dense),
            if close.hovered() {
                c.text
            } else {
                c.text_muted
            },
        );
        if close.clicked() {
            out.actions.push(BrowserAction::CloseTab { tab: tab.id });
        }
        ui.allocate_rect(rect, Sense::hover());
    }
    if pane.new_tab_pending() {
        show_opening_row(ui, theme);
    }

    let plus_rect = egui::Rect::from_min_size(
        ui.cursor().min,
        vec2(theme.sizes.icon_button, theme.sizes.tab_bar),
    );
    let plus = ui.interact(
        plus_rect,
        ui.scope_id().with("browser_new_user_tab"),
        Sense::click(),
    );
    AgentControl::button("browser.tab.new", "New tab").attach(ui, &plus);
    ui.painter().text(
        plus_rect.center(),
        egui::Align2::CENTER_CENTER,
        "+",
        font_regular(theme.text.dense),
        if plus.hovered() { c.text } else { c.text_muted },
    );
    if plus.clicked() {
        pane.segment = BrowserTabSegment::User;
        pane.selected = None;
        pane.opening_tab = true;
        out.actions.push(BrowserAction::OpenUserTab);
    }
    ui.allocate_rect(plus_rect, Sense::hover());
}

fn show_opening_row(ui: &mut Ui, theme: &Theme) {
    let c = theme.colors;
    let label = tab_label("", "");
    let font = font_regular(theme.text.dense);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, c.text);
    let width =
        (galley.size().x + theme.space.s14 * 2.0 + theme.sizes.chip_dot_large + theme.space.s8)
            .min(theme.sizes.sidebar);
    let rect = egui::Rect::from_min_size(ui.cursor().min, vec2(width, theme.sizes.tab_bar));
    ui.painter().rect(
        rect,
        CornerRadius {
            nw: theme.radii.r9,
            ne: theme.radii.r9,
            sw: 0,
            se: 0,
        },
        c.hover,
        Stroke::new(1.0, c.border_strong),
        StrokeKind::Inside,
    );
    ui.painter().circle_filled(
        egui::pos2(rect.left() + theme.space.s14, rect.center().y),
        theme.sizes.chip_dot_large / 2.0,
        c.text_muted,
    );
    let x = rect.left() + theme.space.s14 + theme.sizes.chip_dot_large + theme.space.s8;
    let y = rect.center().y - galley.size().y / 2.0;
    ui.painter().galley(egui::pos2(x, y), galley, c.text);
    ui.allocate_rect(rect, Sense::hover());
}
