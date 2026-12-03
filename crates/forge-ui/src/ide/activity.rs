//! The IDE activity bar, exactly the canvas item order.

use egui::{Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, vec2};

use crate::theme::Theme;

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

    /// Hover text: the label, plus the roadmap milestone for destinations not built yet.
    pub fn tooltip(self) -> String {
        let later = match self {
            ActivityItem::Sessions | ActivityItem::Explorer | ActivityItem::SourceControl => {
                return self.label().to_owned();
            }
            ActivityItem::Planner | ActivityItem::Settings => "coming in M8",
            ActivityItem::Artifacts => "coming in M9",
            ActivityItem::Evidence => "coming in M10",
            ActivityItem::Seo => "coming in M11",
            ActivityItem::Automations => "coming in M12",
            ActivityItem::Search
            | ActivityItem::Specs
            | ActivityItem::Tests
            | ActivityItem::Docs => "not built yet",
        };
        format!("{} \u{b7} {later}", self.label())
    }
}

/// What the activity bar asks the IDE shell to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityAction {
    ShowExplorer,
    ShowSessions,
    ShowSourceControl,
}

impl ActivityItem {
    /// The canvas icon (18 px stroke SVG, tinted at paint time).
    pub fn icon(self) -> crate::icons::Icon {
        use crate::icons;
        match self {
            ActivityItem::Sessions => icons::SESSIONS,
            ActivityItem::Explorer => icons::EXPLORER,
            ActivityItem::Search => icons::SEARCH,
            ActivityItem::SourceControl => icons::BRANCH,
            ActivityItem::Specs => icons::SPECS,
            ActivityItem::Planner => icons::PLANNER,
            ActivityItem::Artifacts => icons::ARTIFACTS,
            ActivityItem::Tests => icons::TESTS,
            ActivityItem::Docs => icons::DOCS,
            ActivityItem::Evidence => icons::EVIDENCE,
            ActivityItem::Automations => icons::AUTOMATIONS,
            ActivityItem::Seo => icons::SEO,
            ActivityItem::Settings => icons::SETTINGS,
        }
    }
}

fn paint_item_icon(ui: &Ui, item: ActivityItem, rect: Rect, color: Color32) {
    item.icon().paint(ui, rect, color);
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

/// Canvas button size.
const BUTTON: f32 = 30.0;
/// Canvas icon size.
const ICON: f32 = 18.0;
/// Canvas gap between buttons.
const GAP: f32 = 3.0;

/// Draw the activity column. `active` is the visible side panel; disabled items are canvas
/// destinations owned by later milestones.
pub fn show_activity_bar(
    ui: &mut Ui,
    theme: &Theme,
    active: ActivityItem,
    sample_mode: bool,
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
    // Canvas: 30 px buttons, 18 px icons, 3 px apart, centred in the 46 px column.
    let button_size = BUTTON.min(width - theme.space.s8);
    let icon_size = ICON.min(button_size - 6.0);
    let left = rect.center().x - button_size / 2.0;
    let mut y = rect.top() + theme.space.s8;
    let items = &ActivityItem::ALL[..12];
    for item in items {
        let button = Rect::from_min_size(Pos2::new(left, y), vec2(button_size, button_size));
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
            let tooltip = item.tooltip();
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
        } else if response.hovered() {
            ui.painter()
                .rect_filled(button, CornerRadius::same(theme.radii.r6), c.hover);
        }
        // Canvas: every item uses the muted text colour; unbuilt ones say so in the tooltip.
        let color = if selected {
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
        y += button_size + GAP;
    }

    let ring = vec2(theme.sizes.ring + 2.0, theme.sizes.ring + 2.0);
    let settings_size = vec2(button_size, button_size);
    let settings_y = rect.bottom() - theme.space.s8 - settings_size.y;
    let rings_bottom = settings_y - theme.space.s8;
    let ring_x = rect.center().x - ring.x / 2.0;
    // Plan-usage rings need real usage numbers from the engines; until then only the sample
    // screenshot draws them, so the real app never shows made-up figures.
    if sample_mode {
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
    }
    let settings = ActivityItem::Settings;
    let button = Rect::from_min_size(Pos2::new(left, settings_y), settings_size);
    let response = ui.interact(
        button,
        ui.scope_id().with("activity-settings"),
        Sense::click(),
    );
    if response.hovered() {
        ui.painter()
            .rect_filled(button, CornerRadius::same(theme.radii.r6), c.hover);
    }
    let color = if response.hovered() {
        c.text
    } else {
        c.text_muted
    };
    response.clone().on_hover_text(settings.tooltip());
    paint_item_icon(
        ui,
        settings,
        Rect::from_center_size(button.center(), vec2(icon_size, icon_size)),
        color,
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
