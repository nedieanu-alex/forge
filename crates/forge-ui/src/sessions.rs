//! The sessions sidebar: filter box, New session, Active/Earlier groups and the ⋯ menu.

use egui::{Color32, CornerRadius, Frame, Margin, RichText, Sense, Stroke, StrokeKind, Ui, vec2};
use forge_core::agent::{SessionRow, SessionStatus};
use forge_core::{SessionId, now_ms};

use crate::agent::state::{filter_sessions, relative_time, split_active_earlier, status_label};
use crate::theme::{Theme, font_medium, font_regular, font_semibold};

/// What the sidebar asks the shell to do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionsOutput {
    /// Create and select a new session.
    pub new_session: bool,
    /// Select this session.
    pub select: Option<SessionId>,
    /// Open the ⋯ menu actions for this session.
    pub rename: Option<SessionId>,
    /// Delete (after confirm) this session.
    pub delete: Option<SessionId>,
    /// Cycle the idle-timeout setting of this session.
    pub idle_timeout: Option<(SessionId, u32)>,
}

/// Draw the sessions panel. Returns actions for the shell to apply.
pub fn show_sessions(
    ui: &mut Ui,
    theme: &Theme,
    rows: &[SessionRow],
    selected: Option<SessionId>,
    filter: &mut String,
    has_project: bool,
) -> SessionsOutput {
    let c = theme.colors;
    let mut output = SessionsOutput::default();

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(
            RichText::new("Sessions")
                .font(font_semibold(theme.text.dense))
                .color(c.text),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(10.0);
            let plus = ui.add_enabled(
                has_project,
                egui::Button::new(RichText::new("+").size(theme.text.base).color(c.text_2))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::NONE),
            );
            if plus.clicked() {
                output.new_session = true;
            }
        });
    });
    ui.add_space(4.0);

    Frame::new()
        .fill(c.surface)
        .stroke(Stroke::new(1.0, c.border))
        .corner_radius(CornerRadius::same(theme.radii.r8))
        .inner_margin(Margin::symmetric(8, 0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width() - 20.0);
            let edit = egui::TextEdit::singleline(filter)
                .hint_text(RichText::new("Filter sessions").color(c.text_disabled))
                .frame(egui::Frame::NONE)
                .font(font_regular(theme.text.small))
                .desired_width(f32::INFINITY);
            ui.add(edit);
        });

    ui.add_space(8.0);

    if !has_project {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("Open a folder to start.")
                    .size(theme.text.dense)
                    .color(c.text_muted),
            );
            ui.label(
                RichText::new("Sessions live in a project.")
                    .size(theme.text.small)
                    .color(c.text_disabled),
            );
        });
        return output;
    }

    let filtered = filter_sessions(rows, filter);
    if filtered.is_empty() {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(if rows.is_empty() {
                    "No sessions yet"
                } else {
                    "No matches"
                })
                .size(theme.text.dense)
                .color(c.text_muted),
            );
            if rows.is_empty() {
                let button = ui.add(
                    egui::Button::new(
                        RichText::new("New session")
                            .font(font_medium(theme.text.dense))
                            .color(c.primary_text),
                    )
                    .fill(c.primary_bg)
                    .corner_radius(CornerRadius::same(theme.radii.r8)),
                );
                if button.clicked() {
                    output.new_session = true;
                }
            }
        });
        return output;
    }

    let (active, earlier) = split_active_earlier(&filtered);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !active.is_empty() {
                group_header(ui, theme, "Active");
                for row in &active {
                    session_row(ui, theme, row, selected, &mut output);
                }
            }
            if !earlier.is_empty() {
                group_header(ui, theme, "Earlier");
                for row in &earlier {
                    session_row(ui, theme, row, selected, &mut output);
                }
            }
        });
    output
}

fn group_header(ui: &mut Ui, theme: &Theme, label: &str) {
    ui.add_space(4.0);
    ui.label(
        RichText::new(label)
            .size(theme.text.meta)
            .color(theme.colors.text_muted),
    );
    ui.add_space(2.0);
}

fn status_color(theme: &Theme, status: SessionStatus) -> Color32 {
    let c = theme.colors;
    match status {
        SessionStatus::Running => c.ok,
        SessionStatus::PlanWaiting => c.warn,
        SessionStatus::Idle => c.dot_idle,
    }
}

fn session_row(
    ui: &mut Ui,
    theme: &Theme,
    row: &SessionRow,
    selected: Option<SessionId>,
    output: &mut SessionsOutput,
) {
    let c = theme.colors;
    let is_selected = selected == Some(row.session.id);
    let width = ui.available_width();
    let height = 30.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if is_selected {
        ui.painter().rect(
            rect,
            CornerRadius::same(theme.radii.r7),
            c.selected,
            Stroke::NONE,
            StrokeKind::Inside,
        );
    } else if response.hovered() {
        ui.painter().rect(
            rect,
            CornerRadius::same(theme.radii.r7),
            c.hover,
            Stroke::NONE,
            StrokeKind::Inside,
        );
    }
    ui.painter().circle_filled(
        rect.left_center() + vec2(12.0, 0.0),
        theme.sizes.chip_dot / 2.0,
        status_color(theme, row.status),
    );
    ui.painter().text(
        rect.left_center() + vec2(22.0, 0.0),
        egui::Align2::LEFT_CENTER,
        &row.session.title,
        font_regular(theme.text.dense),
        if is_selected { c.text } else { c.text_2 },
    );
    let right = match row.status {
        SessionStatus::Running | SessionStatus::PlanWaiting => status_label(row).to_owned(),
        SessionStatus::Idle => {
            relative_time(row.last_active_ms.max(0) as u64, now_ms().max(0) as u64)
        }
    };
    ui.painter().text(
        rect.right_center() - vec2(8.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        right,
        font_regular(theme.text.meta),
        c.text_muted,
    );
    if response.clicked() {
        output.select = Some(row.session.id);
    }
    // ⋯ menu on right-click or hover-adjacent click is simplified to a context menu.
    response.context_menu(|ui| {
        if ui.button("Rename…").clicked() {
            output.rename = Some(row.session.id);
            ui.close();
        }
        ui.label(
            RichText::new("Ask model — in ⋯ settings")
                .size(theme.text.small)
                .color(c.text_disabled),
        );
        for (label, seconds) in [
            ("Idle timeout: 10 min", 600u32),
            ("Idle timeout: 30 min", 1800),
            ("Idle timeout: 1 h", 3600),
        ] {
            if ui.button(label).clicked() {
                output.idle_timeout = Some((row.session.id, seconds));
                ui.close();
            }
        }
        if ui.button("Delete session…").clicked() {
            output.delete = Some(row.session.id);
            ui.close();
        }
    });
}
