//! The sessions sidebar: filter box, New session, Active/Earlier groups and the ⋯ menu.

use std::collections::HashMap;

use egui::{Color32, CornerRadius, Frame, Margin, RichText, Sense, Stroke, StrokeKind, Ui, vec2};
use forge_core::agent::{ModelChoice, ModelId, SessionRow, SessionStatus};
use forge_core::ipc::EngineInfo;
use forge_core::ui_drive::UiRegion;
use forge_core::{SessionId, now_ms};

use crate::agent::state::{
    SessionUi, filter_sessions, relative_time, split_active_earlier, status_label,
};
use crate::drive::{AgentControl, agent_list, agent_region};
use crate::theme::{Theme, font_medium, font_regular, font_semibold};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameResolution {
    Editing,
    /// Commit this trimmed title.
    Commit(String),
    Cancel,
}

/// Enter commits a non-empty trimmed title; Escape or an empty commit cancels.
pub fn resolve_rename(draft: &str, enter: bool, escape: bool) -> RenameResolution {
    if escape {
        return RenameResolution::Cancel;
    }
    if !enter {
        return RenameResolution::Editing;
    }
    let title = draft.trim();
    if title.is_empty() {
        RenameResolution::Cancel
    } else {
        RenameResolution::Commit(title.to_owned())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionMenuOutput {
    pub rename: Option<SessionId>,
    /// Delete (after confirm) this session.
    pub delete: Option<SessionId>,
    pub idle_timeout: Option<(SessionId, u32)>,
    /// Set or clear the Ask-model override. The inner `None` means the engine default.
    pub ask_model: Option<(SessionId, Option<ModelId>)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionsOutput {
    pub new_session: bool,
    pub select: Option<SessionId>,
    pub menu: SessionMenuOutput,
    pub rename_commit: Option<(SessionId, String)>,
    pub rename_cancel: Option<SessionId>,
}

/// Draw the sessions panel. Returns actions for the shell to apply.
#[allow(clippy::too_many_arguments)]
pub fn show_sessions(
    ui: &mut Ui,
    theme: &Theme,
    rows: &[SessionRow],
    selected: Option<SessionId>,
    filter: &mut String,
    has_project: bool,
    session_ui: &mut HashMap<SessionId, SessionUi>,
    engines: &[EngineInfo],
) -> SessionsOutput {
    let c = theme.colors;
    let mut output = SessionsOutput::default();
    agent_region(ui, UiRegion::Sessions);

    ui.add_space(theme.space.s10);
    ui.horizontal(|ui| {
        ui.add_space(theme.space.s12);
        ui.label(
            RichText::new("SESSIONS")
                .font(font_semibold(theme.text.micro))
                .color(c.text_muted),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(theme.space.s12);
            let plus = ui.add(
                egui::Button::new(RichText::new("+").size(theme.text.base).color(c.text_2))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::NONE)
                    .min_size(vec2(theme.sizes.small_btn, theme.sizes.small_btn)),
            );
            AgentControl::button("sessions.new.plus", "New session")
                .action("session.create")
                .attach(ui, &plus);
            if plus.clicked() {
                output.new_session = true;
            }
        });
    });
    ui.add_space(theme.space.s6);

    ui.horizontal(|ui| {
        ui.add_space(theme.space.s10);
        let width = (ui.available_width() - theme.space.s10).max(80.0);
        let (rect, _) = ui.allocate_exact_size(vec2(width, theme.sizes.button), Sense::hover());
        ui.painter().rect(
            rect,
            CornerRadius::same(theme.radii.r7),
            c.surface,
            Stroke::new(1.0, c.border_strong),
            StrokeKind::Inside,
        );
        let edit_rect = rect.shrink2(vec2(theme.space.s8, theme.space.s4));
        let mut edit_ui = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect));
        let edit = egui::TextEdit::singleline(filter)
            .hint_text(RichText::new("Filter sessions").color(c.text_disabled))
            .frame(egui::Frame::NONE)
            .font(font_regular(theme.text.small))
            .desired_width(f32::INFINITY);
        let edit_response = edit_ui.add(edit);
        AgentControl::text_input("sessions.filter", "Filter sessions")
            .attach(&edit_ui, &edit_response);
    });
    ui.add_space(theme.space.s8);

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
            ui.add_space(theme.space.s10);
            let open = ui
                .add(crate::shell::primary_button(
                    theme,
                    crate::copy::MENU_OPEN_FOLDER,
                ))
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            AgentControl::button("sessions.open_folder", crate::copy::MENU_OPEN_FOLDER)
                .attach(ui, &open);
            if open.clicked() {
                // No project: the shell turns this into the folder picker.
                output.new_session = true;
            }
        });
        return output;
    }

    let filtered = filter_sessions(rows, filter);
    agent_list(ui, ui.unique_id(), filtered.len(), 1, filtered.len());
    let bottom_height = 50.0;
    let list_height = (ui.available_height() - bottom_height).max(40.0);
    egui::ScrollArea::vertical()
        .max_height(list_height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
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
                });
                return;
            }
            let (active, earlier) = split_active_earlier(&filtered);
            if !active.is_empty() {
                group_header(ui, theme, "Active", true);
                for row in &active {
                    session_row_wrapped(ui, theme, row, selected, session_ui, engines, &mut output);
                }
            }
            if !earlier.is_empty() {
                group_header(ui, theme, "Earlier", false);
                for row in &earlier {
                    session_row_wrapped(ui, theme, row, selected, session_ui, engines, &mut output);
                }
            }
        });

    let line_y = ui.cursor().top() + 0.5;
    ui.painter()
        .hline(ui.max_rect().x_range(), line_y, Stroke::new(1.0, c.border));
    ui.add_space(theme.space.s10);
    ui.horizontal(|ui| {
        ui.add_space(theme.space.s10);
        let width = (ui.available_width() - theme.space.s10).max(80.0);
        let button = ui.add(
            egui::Button::new(
                RichText::new("New session")
                    .font(font_medium(theme.text.dense))
                    .color(c.primary_text),
            )
            .fill(c.primary_bg)
            .stroke(Stroke::new(1.0, c.primary_bg))
            .corner_radius(CornerRadius::same(theme.radii.r8))
            .min_size(vec2(width, 30.0)),
        );
        AgentControl::button("sessions.new", "New session")
            .action("session.create")
            .attach(ui, &button);
        if button.clicked() {
            output.new_session = true;
        }
    });

    output
}

fn group_header(ui: &mut Ui, theme: &Theme, label: &str, first: bool) {
    ui.add_space(if first {
        theme.space.s6
    } else {
        theme.space.s12
    });
    ui.horizontal(|ui| {
        ui.add_space(theme.space.s14);
        ui.label(
            RichText::new(label)
                .font(font_regular(theme.text.micro))
                .color(theme.colors.text_muted),
        );
    });
    ui.add_space(theme.space.s4);
}

#[allow(clippy::too_many_arguments)]
fn session_row_wrapped(
    ui: &mut Ui,
    theme: &Theme,
    row: &SessionRow,
    selected: Option<SessionId>,
    session_ui: &mut HashMap<SessionId, SessionUi>,
    engines: &[EngineInfo],
    output: &mut SessionsOutput,
) {
    ui.horizontal(|ui| {
        ui.add_space(theme.space.s6);
        let width = (ui.available_width() - theme.space.s6).max(80.0);
        session_row(
            ui,
            theme,
            row,
            selected,
            width,
            session_ui.get_mut(&row.session.id),
            engines,
            output,
        );
    });
}

fn status_color(theme: &Theme, status: SessionStatus) -> Color32 {
    let c = theme.colors;
    match status {
        SessionStatus::Running => c.ok,
        SessionStatus::PlanWaiting => c.warn,
        SessionStatus::Idle => c.dot_idle,
    }
}

#[allow(clippy::too_many_arguments)]
fn session_row(
    ui: &mut Ui,
    theme: &Theme,
    row: &SessionRow,
    selected: Option<SessionId>,
    width: f32,
    session_ui: Option<&mut SessionUi>,
    engines: &[EngineInfo],
    output: &mut SessionsOutput,
) {
    let c = theme.colors;
    let is_selected = selected == Some(row.session.id);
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

    let menu_rect =
        egui::Rect::from_center_size(rect.right_center() - vec2(14.0, 0.0), vec2(20.0, 22.0));
    let menu_response = ui.interact(
        menu_rect,
        ui.scope_id().with(("session-menu", row.session.id)),
        Sense::click(),
    );
    let show_menu_button = response.hovered() || menu_response.hovered();
    let id_tail = row.session.id.0;
    AgentControl::row(format!("session.row:{id_tail}"), row.session.title.as_str())
        .selected(is_selected)
        .attach(ui, &response);
    AgentControl::button(format!("session.menu:{id_tail}"), "Session menu")
        .attach(ui, &menu_response);

    let mut editing = false;
    if let Some(ui_state) = session_ui
        && let Some(draft) = ui_state.rename.as_mut()
    {
        editing = true;
        let edit_rect = rect.shrink2(vec2(theme.space.s8, 3.0));
        let mut edit_ui = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect));
        let edit = egui::TextEdit::singleline(draft)
            .frame(egui::Frame::NONE)
            .font(font_regular(theme.text.dense))
            .text_color(c.text)
            .desired_width(f32::INFINITY);
        let edit_response = edit_ui.add(edit);
        AgentControl::text_input(format!("session.rename:{id_tail}"), "Rename session")
            .attach(&edit_ui, &edit_response);
        if !edit_response.has_focus() && !edit_response.lost_focus() {
            edit_response.request_focus();
        }
        let enter = edit_response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let escape = edit_response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
        match resolve_rename(draft, enter, escape) {
            RenameResolution::Editing => {}
            RenameResolution::Commit(title) => {
                output.rename_commit = Some((row.session.id, title));
            }
            RenameResolution::Cancel => {
                output.rename_cancel = Some(row.session.id);
            }
        }
    }

    if !editing {
        ui.painter().circle_filled(
            rect.left_center() + vec2(12.0, 0.0),
            theme.sizes.chip_dot / 2.0,
            status_color(theme, row.status),
        );
        let right = match row.status {
            SessionStatus::Running | SessionStatus::PlanWaiting => status_label(row).to_owned(),
            SessionStatus::Idle => {
                relative_time(row.last_active_ms.max(0) as u64, now_ms().max(0) as u64)
            }
        };
        let meta_font = font_regular(theme.text.meta);
        let right_inset = if show_menu_button { 32.0 } else { 8.0 };
        let meta_right = rect.right() - right_inset;
        let title_right = meta_right - 40.0;
        let clip = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.top()),
            egui::pos2(title_right.max(rect.left() + 40.0), rect.bottom()),
        );
        ui.painter().with_clip_rect(clip).text(
            rect.left_center() + vec2(22.0, 0.0),
            egui::Align2::LEFT_CENTER,
            &row.session.title,
            font_regular(theme.text.dense),
            if is_selected { c.text } else { c.text_2 },
        );
        ui.painter().text(
            egui::pos2(meta_right, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            right,
            meta_font,
            c.text_muted,
        );
        if show_menu_button {
            ui.painter().text(
                menu_rect.center(),
                egui::Align2::CENTER_CENTER,
                "\u{2026}",
                egui::FontId::monospace(theme.text.base),
                if menu_response.hovered() {
                    c.text
                } else {
                    c.text_muted
                },
            );
        }
    }

    if response.clicked() && !menu_response.clicked() {
        output.select = Some(row.session.id);
    }

    let frame = popup_frame(theme);
    egui::Popup::menu(&menu_response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .gap(4.0)
        .frame(frame)
        .width(190.0)
        .show(|ui| session_menu_contents(ui, theme, row, engines, &mut output.menu));
    egui::Popup::context_menu(&response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(popup_frame(theme))
        .width(190.0)
        .show(|ui| session_menu_contents(ui, theme, row, engines, &mut output.menu));
}

pub(crate) fn popup_frame(theme: &Theme) -> Frame {
    Frame::new()
        .fill(theme.colors.surface_2)
        .stroke(Stroke::new(1.0, theme.colors.border_strong))
        .corner_radius(CornerRadius::same(theme.radii.r8))
        .inner_margin(Margin::same(6))
}

fn menu_label(text: &str, theme: &Theme, color: Color32) -> RichText {
    RichText::new(text)
        .font(font_regular(theme.text.dense))
        .color(color)
}

/// Contents of the session menu, shared by the sidebar row and the composer button.
pub fn session_menu_contents(
    ui: &mut Ui,
    theme: &Theme,
    row: &SessionRow,
    engines: &[EngineInfo],
    output: &mut SessionMenuOutput,
) {
    let c = theme.colors;
    let id_tail = row.session.id.0;
    let rename = ui.button(menu_label("Rename\u{2026}", theme, c.text_2));
    AgentControl::menu_item(format!("session.menu.rename:{id_tail}"), "Rename\u{2026}")
        .attach(ui, &rename);
    if rename.clicked() {
        output.rename = Some(row.session.id);
        egui::Popup::close_all(ui.ctx());
    }

    let engine = engines.iter().find(|info| info.kind == row.settings.engine);
    let ask = ui.menu_button(menu_label("Ask model", theme, c.text_2), |ui| {
        let default = ui.button(menu_label("Default", theme, c.text_2));
        AgentControl::menu_item(format!("session.menu.ask_default:{id_tail}"), "Default")
            .attach(ui, &default);
        if default.clicked() {
            output.ask_model = Some((row.session.id, None));
            egui::Popup::close_all(ui.ctx());
        }
        if let Some(engine) = engine {
            let models = engine
                .model_choices
                .iter()
                .filter_map(|choice| match choice {
                    ModelChoice::Model { model } => Some(model),
                    _ => None,
                })
                .enumerate();
            for (index, model) in models {
                let item = ui.button(menu_label(model.as_str(), theme, c.text_2));
                AgentControl::menu_item(
                    format!("session.menu.ask_model_{index}:{id_tail}"),
                    model.as_str(),
                )
                .attach(ui, &item);
                if item.clicked() {
                    output.ask_model = Some((row.session.id, Some(model.clone())));
                    egui::Popup::close_all(ui.ctx());
                }
            }
        }
    });
    AgentControl::menu_item(format!("session.menu.ask_model:{id_tail}"), "Ask model")
        .attach(ui, &ask.response);

    let idle = ui.menu_button(menu_label("Idle timeout", theme, c.text_2), |ui| {
        for (label, seconds) in [("10 min", 600u32), ("30 min", 1800), ("1 h", 3600)] {
            let item = ui.button(menu_label(label, theme, c.text_2));
            AgentControl::menu_item(format!("session.menu.idle_{seconds}:{id_tail}"), label)
                .attach(ui, &item);
            if item.clicked() {
                output.idle_timeout = Some((row.session.id, seconds));
                egui::Popup::close_all(ui.ctx());
            }
        }
    });
    AgentControl::menu_item(format!("session.menu.idle:{id_tail}"), "Idle timeout")
        .attach(ui, &idle.response);

    let delete = ui.button(menu_label("Delete session\u{2026}", theme, c.text_2));
    AgentControl::menu_item(
        format!("session.menu.delete:{id_tail}"),
        "Delete session\u{2026}",
    )
    .action("session.delete")
    .protected()
    .attach(ui, &delete);
    if delete.clicked() {
        output.delete = Some(row.session.id);
        egui::Popup::close_all(ui.ctx());
    }
}
