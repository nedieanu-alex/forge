//! The IDE activity bar, exactly the canvas item order.

use egui::{Align2, Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, vec2};

use crate::theme::{Theme, font_regular};

/// One activity-bar destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityItem {
    Sessions,
    Explorer,
    Search,
    SourceControl,
    Specs,
    Planner,
    Artifacts,
    Tests,
    Docs,
    Evidence,
    Automations,
    Seo,
    Settings,
}

impl ActivityItem {
    /// Every canvas item in top-to-bottom order, with Settings last (it renders at the bottom).
    pub const ALL: [ActivityItem; 13] = [
        ActivityItem::Sessions,
        ActivityItem::Explorer,
        ActivityItem::Search,
        ActivityItem::SourceControl,
        ActivityItem::Specs,
        ActivityItem::Planner,
        ActivityItem::Artifacts,
        ActivityItem::Tests,
        ActivityItem::Docs,
        ActivityItem::Evidence,
        ActivityItem::Automations,
        ActivityItem::Seo,
        ActivityItem::Settings,
    ];

    /// Canvas label.
    pub fn label(self) -> &'static str {
        match self {
            ActivityItem::Sessions => "Sessions",
            ActivityItem::Explorer => "Explorer",
            ActivityItem::Search => "Search",
            ActivityItem::SourceControl => "Source control",
            ActivityItem::Specs => "Specs",
            ActivityItem::Planner => "Planner",
            ActivityItem::Artifacts => "Artifacts",
            ActivityItem::Tests => "Tests",
            ActivityItem::Docs => "Docs",
            ActivityItem::Evidence => "Evidence",
            ActivityItem::Automations => "Automations",
            ActivityItem::Seo => "SEO",
            ActivityItem::Settings => "Settings",
        }
    }

    /// Whether S1 wires the destination. Later milestones render disabled with a tooltip.
    pub fn enabled(self) -> bool {
        matches!(
            self,
            ActivityItem::Sessions | ActivityItem::Explorer | ActivityItem::SourceControl
        )
    }
}

/// What the activity bar asks the IDE shell to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityAction {
    ShowExplorer,
    ShowSessions,
    ShowSourceControl,
}

fn point(rect: Rect, x: f32, y: f32) -> Pos2 {
    Pos2::new(
        rect.left() + rect.width() * x,
        rect.top() + rect.height() * y,
    )
}

fn polyline(ui: &Ui, rect: Rect, points: &[(f32, f32)], color: Color32) {
    let pts: Vec<Pos2> = points.iter().map(|(x, y)| point(rect, *x, *y)).collect();
    ui.painter()
        .add(egui::Shape::line(pts, Stroke::new(1.4, color)));
}

fn stroke_rect(ui: &Ui, rect: Rect, color: Color32) {
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.3, color),
        egui::StrokeKind::Inside,
    );
}

fn paint_item_icon(ui: &Ui, item: ActivityItem, rect: Rect, color: Color32) {
    let r = rect.shrink(2.0);
    match item {
        ActivityItem::Sessions => {
            stroke_rect(
                ui,
                Rect::from_min_size(
                    point(r, 0.1, 0.15),
                    vec2(r.width() * 0.8, r.height() * 0.55),
                ),
                color,
            );
            polyline(ui, r, &[(0.3, 0.7), (0.3, 0.9), (0.55, 0.7)], color);
        }
        ActivityItem::Explorer => {
            polyline(
                ui,
                r,
                &[
                    (0.25, 0.1),
                    (0.25, 0.9),
                    (0.75, 0.9),
                    (0.75, 0.3),
                    (0.55, 0.1),
                    (0.25, 0.1),
                ],
                color,
            );
            polyline(ui, r, &[(0.55, 0.1), (0.55, 0.3), (0.75, 0.3)], color);
        }
        ActivityItem::Search | ActivityItem::Evidence => {
            ui.painter().circle_stroke(
                point(r, 0.43, 0.43),
                r.width() * 0.28,
                Stroke::new(1.4, color),
            );
            polyline(ui, r, &[(0.63, 0.63), (0.86, 0.86)], color);
            if item == ActivityItem::Evidence {
                polyline(ui, r, &[(0.2, 0.1), (0.2, 0.85)], color);
            }
        }
        ActivityItem::SourceControl => {
            for (x, y) in [(0.25, 0.18), (0.25, 0.82), (0.75, 0.28)] {
                ui.painter().circle_stroke(
                    point(r, x, y),
                    r.width() * 0.13,
                    Stroke::new(1.2, color),
                );
            }
            polyline(ui, r, &[(0.25, 0.31), (0.25, 0.69)], color);
            polyline(ui, r, &[(0.34, 0.73), (0.65, 0.36)], color);
        }
        ActivityItem::Specs | ActivityItem::Docs => {
            stroke_rect(
                ui,
                Rect::from_min_size(
                    point(r, 0.22, 0.12),
                    vec2(r.width() * 0.56, r.height() * 0.76),
                ),
                color,
            );
            for y in [0.35, 0.52, 0.69] {
                polyline(ui, r, &[(0.35, y), (0.65, y)], color);
            }
        }
        ActivityItem::Planner => {
            for (x, h) in [(0.18, 0.75), (0.43, 0.48), (0.68, 0.32)] {
                stroke_rect(
                    ui,
                    Rect::from_min_size(
                        point(r, x, 0.88 - h),
                        vec2(r.width() * 0.17, r.height() * h),
                    ),
                    color,
                );
            }
        }
        ActivityItem::Artifacts => {
            stroke_rect(
                ui,
                Rect::from_min_size(point(r, 0.1, 0.15), vec2(r.width() * 0.8, r.height() * 0.7)),
                color,
            );
            polyline(
                ui,
                r,
                &[(0.1, 0.42), (0.9, 0.42), (0.48, 0.42), (0.48, 0.85)],
                color,
            );
        }
        ActivityItem::Tests => {
            polyline(
                ui,
                r,
                &[
                    (0.38, 0.1),
                    (0.62, 0.1),
                    (0.55, 0.1),
                    (0.55, 0.42),
                    (0.82, 0.82),
                    (0.18, 0.82),
                    (0.45, 0.42),
                    (0.45, 0.1),
                ],
                color,
            );
        }
        ActivityItem::Automations => {
            stroke_rect(
                ui,
                Rect::from_min_size(point(r, 0.1, 0.15), vec2(r.width() * 0.3, r.height() * 0.3)),
                color,
            );
            stroke_rect(
                ui,
                Rect::from_min_size(point(r, 0.6, 0.58), vec2(r.width() * 0.3, r.height() * 0.3)),
                color,
            );
            polyline(
                ui,
                r,
                &[(0.4, 0.3), (0.62, 0.3), (0.75, 0.45), (0.75, 0.58)],
                color,
            );
        }
        ActivityItem::Seo => {
            polyline(
                ui,
                r,
                &[(0.12, 0.78), (0.38, 0.52), (0.55, 0.68), (0.86, 0.28)],
                color,
            );
            polyline(ui, r, &[(0.68, 0.28), (0.86, 0.28), (0.86, 0.46)], color);
        }
        ActivityItem::Settings => {
            ui.painter()
                .circle_stroke(rect.center(), r.width() * 0.16, Stroke::new(1.3, color));
            for n in 0..8 {
                let angle = n as f32 * std::f32::consts::TAU / 8.0;
                let d = vec2(angle.cos(), angle.sin());
                ui.painter().line_segment(
                    [
                        rect.center() + d * r.width() * 0.28,
                        rect.center() + d * r.width() * 0.4,
                    ],
                    Stroke::new(1.2, color),
                );
            }
        }
    }
}

fn plan_ring(ui: &Ui, rect: Rect, theme: &Theme, fraction: f32, color: Color32, label: &str) {
    let c = theme.colors;
    ui.painter().circle_stroke(
        rect.center(),
        rect.width() / 2.0 - 1.5,
        Stroke::new(2.0, c.border_strong),
    );
    let radius = rect.width() / 2.0 - 1.5;
    let steps = 24;
    let mut points = Vec::new();
    for step in 0..=steps {
        let t = step as f32 / steps as f32 * fraction.clamp(0.0, 1.0);
        let angle = -std::f32::consts::FRAC_PI_2 + t * std::f32::consts::TAU;
        points.push(rect.center() + vec2(angle.cos(), angle.sin()) * radius);
    }
    if points.len() > 1 {
        ui.painter()
            .add(egui::Shape::line(points, Stroke::new(2.0, color)));
    }
    let response = ui.interact(
        rect,
        ui.scope_id().with(("plan-ring", label)),
        Sense::hover(),
    );
    response.on_hover_text(label);
}

/// Draw the activity column. `active` is the visible side panel; disabled items are canvas
/// destinations owned by later milestones.
pub fn show_activity_bar(
    ui: &mut Ui,
    theme: &Theme,
    active: ActivityItem,
) -> Option<ActivityAction> {
    let c = theme.colors;
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, CornerRadius::ZERO, c.panel);
    ui.painter().vline(
        rect.right() - 0.5,
        rect.y_range(),
        Stroke::new(1.0, c.border),
    );
    let mut action = None;
    let width = rect.width();
    let icon_size = 18.0_f32.min(width - 12.0);
    let button_size = width - theme.space.s8;
    let mut y = rect.top() + theme.space.s8;
    let items = &ActivityItem::ALL[..12];
    for item in items {
        let button = Rect::from_min_size(
            Pos2::new(rect.left() + theme.space.s4, y),
            vec2(button_size, button_size),
        );
        let response = ui.interact(
            button,
            ui.scope_id().with(("activity", item.label())),
            Sense::click(),
        );
        let enabled = item.enabled();
        if enabled && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if response.hovered() {
            let tooltip = if enabled {
                item.label().to_owned()
            } else {
                format!("{} · later milestone", item.label())
            };
            response.clone().on_hover_text(tooltip);
        }
        let selected = *item == active;
        if selected {
            ui.painter()
                .rect_filled(button, CornerRadius::same(theme.radii.r6), c.selected);
            ui.painter().vline(
                button.left() + 0.5,
                button.y_range(),
                Stroke::new(2.0, c.text),
            );
        } else if response.hovered() && enabled {
            ui.painter()
                .rect_filled(button, CornerRadius::same(theme.radii.r6), c.hover);
        }
        let color = if !enabled {
            c.text_disabled
        } else if selected {
            c.text_strong
        } else if response.hovered() {
            c.text
        } else {
            c.text_muted
        };
        paint_item_icon(
            ui,
            *item,
            Rect::from_center_size(button.center(), vec2(icon_size, icon_size)),
            color,
        );
        if enabled && response.clicked() {
            action = Some(match item {
                ActivityItem::Sessions => ActivityAction::ShowSessions,
                ActivityItem::SourceControl => ActivityAction::ShowSourceControl,
                _ => ActivityAction::ShowExplorer,
            });
        }
        y += button_size + theme.space.s4;
    }

    let ring = vec2(theme.sizes.ring + 2.0, theme.sizes.ring + 2.0);
    let settings_size = vec2(button_size, button_size);
    let settings_y = rect.bottom() - theme.space.s8 - settings_size.y;
    let rings_bottom = settings_y - theme.space.s8;
    let ring_x = rect.center().x - ring.x / 2.0;
    plan_ring(
        ui,
        Rect::from_min_size(
            Pos2::new(ring_x, rings_bottom - ring.y * 2.0 - theme.space.s6),
            ring,
        ),
        theme,
        0.72,
        c.engine_claude,
        "Claude Code plan left (sample)",
    );
    plan_ring(
        ui,
        Rect::from_min_size(Pos2::new(ring_x, rings_bottom - ring.y), ring),
        theme,
        0.95,
        c.text,
        "Codex plan left (sample)",
    );
    let settings = ActivityItem::Settings;
    let button = Rect::from_min_size(
        Pos2::new(rect.left() + theme.space.s4, settings_y),
        settings_size,
    );
    let response = ui.interact(
        button,
        ui.scope_id().with("activity-settings"),
        Sense::click(),
    );
    response.clone().on_hover_text("Settings · later milestone");
    paint_item_icon(
        ui,
        settings,
        Rect::from_center_size(button.center(), vec2(icon_size, icon_size)),
        c.text_disabled,
    );
    ui.painter().text(
        Pos2::new(rect.center().x, rect.bottom() - 1.0),
        Align2::CENTER_BOTTOM,
        "",
        font_regular(theme.text.micro),
        c.text_muted,
    );
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_bar_has_all_canvas_items() {
        let labels: Vec<_> = ActivityItem::ALL.iter().map(|item| item.label()).collect();
        assert_eq!(
            labels,
            [
                "Sessions",
                "Explorer",
                "Search",
                "Source control",
                "Specs",
                "Planner",
                "Artifacts",
                "Tests",
                "Docs",
                "Evidence",
                "Automations",
                "SEO",
                "Settings",
            ]
        );
    }
}
