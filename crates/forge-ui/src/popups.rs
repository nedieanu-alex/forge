//! Centred confirmation dialogs (rewind, delete session) in canvas style.

use egui::{Align2, Area, CornerRadius, Frame, Margin, Order, RichText, Stroke, Ui, vec2};
use forge_core::SessionId;

use crate::drive::AgentControl;
use crate::theme::{Theme, font_medium, font_regular, font_semibold};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogChoice {
    Pending,
    Confirmed,
    /// The user cancelled or pressed Escape.
    Cancelled,
}

/// The rewind confirmation from §6.6.
pub fn rewind_dialog(ui: &mut Ui, theme: &Theme, checkpoint: u32) -> DialogChoice {
    confirm_dialog(
        ui,
        theme,
        ConfirmCopy {
            id: "rewind_dialog",
            agent_id: "dialog.rewind.confirm",
            cancel_agent_id: "dialog.rewind.cancel",
            title: &format!("Rewind files to checkpoint {checkpoint}?"),
            body: "Changes from later turns will be reverted. A snapshot is kept so you can undo.",
            confirm_label: "Rewind",
        },
    )
}

pub fn delete_dialog(ui: &mut Ui, theme: &Theme, title: &str) -> DialogChoice {
    confirm_dialog(
        ui,
        theme,
        ConfirmCopy {
            id: "delete_session_dialog",
            agent_id: "dialog.delete_session.confirm",
            cancel_agent_id: "dialog.delete_session.cancel",
            title: &format!("Delete “{title}”?"),
            body: "The session and its transcript are removed. Files in the project are untouched.",
            confirm_label: "Delete",
        },
    )
}

struct ConfirmCopy<'a> {
    id: &'a str,
    agent_id: &'a str,
    cancel_agent_id: &'a str,
    title: &'a str,
    body: &'a str,
    confirm_label: &'a str,
}

#[allow(deprecated)]
fn confirm_dialog(ui: &mut Ui, theme: &Theme, copy: ConfirmCopy<'_>) -> DialogChoice {
    let ConfirmCopy {
        id,
        agent_id,
        cancel_agent_id,
        title,
        body,
        confirm_label,
    } = copy;
    let c = theme.colors;
    let mut choice = DialogChoice::Pending;
    let screen = ui.ctx().input(|i| i.viewport_rect());
    // Dim the shell behind the dialog.
    Area::new(egui::Id::new((id, "dim")))
        .order(Order::Foreground)
        .show(ui.ctx(), |ui| {
            ui.painter().rect_filled(screen, 0, c.shadow);
        });
    Area::new(egui::Id::new(id))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ui.ctx(), |ui| {
            Frame::new()
                .fill(c.surface_2)
                .stroke(Stroke::new(1.0, c.border_strong))
                .corner_radius(CornerRadius::same(theme.radii.r12))
                .inner_margin(Margin::same(theme.space.s18 as i8))
                .show(ui, |ui| {
                    ui.set_width(340.0);
                    ui.label(
                        RichText::new(title)
                            .font(font_semibold(theme.text.base))
                            .color(c.text),
                    );
                    ui.add_space(theme.space.s8);
                    ui.label(
                        RichText::new(body)
                            .font(font_regular(theme.text.dense))
                            .color(c.text_muted),
                    );
                    ui.add_space(theme.space.s16);
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let confirm = ui.add(
                                egui::Button::new(
                                    RichText::new(confirm_label)
                                        .font(font_medium(theme.text.dense))
                                        .color(c.primary_text),
                                )
                                .fill(c.primary_bg)
                                .corner_radius(CornerRadius::same(theme.radii.r8)),
                            );
                            AgentControl::button(agent_id, confirm_label)
                                .protected()
                                .attach(ui, &confirm);
                            if confirm.clicked() {
                                choice = DialogChoice::Confirmed;
                            }
                            let cancel = ui.add(
                                egui::Button::new(
                                    RichText::new("Cancel")
                                        .font(font_regular(theme.text.dense))
                                        .color(c.text_2),
                                )
                                .fill(c.surface)
                                .stroke(Stroke::new(1.0, c.border))
                                .corner_radius(CornerRadius::same(theme.radii.r8)),
                            );
                            AgentControl::button(cancel_agent_id, "Cancel").attach(ui, &cancel);
                            if cancel.clicked() {
                                choice = DialogChoice::Cancelled;
                            }
                        });
                    });
                });
        });
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        choice = DialogChoice::Cancelled;
    }
    choice
}

/// Pure logic for the rewind dialog so tests do not need egui input: confirm sends the
/// rewind command with the dialog's checkpoint; cancel and Escape drop it.
pub fn rewind_dialog_resolves(
    choice: DialogChoice,
    session: SessionId,
    checkpoint: u32,
) -> Option<(SessionId, u32)> {
    match choice {
        DialogChoice::Confirmed => Some((session, checkpoint)),
        _ => None,
    }
}
