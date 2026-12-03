//! The 24 px status bar: branch, running count and daemon link state; Terminal and version.

use egui::{RichText, Ui, vec2};

use forge_core::agent::SessionStatus;

use crate::agent::port::PortConnection;
use crate::agent::state::AgentState;
use crate::theme::{Theme, font_regular};

/// Draw the status bar contents into its 24 px strip.
pub fn show_status_bar(
    ui: &mut Ui,
    theme: &Theme,
    state: Option<&AgentState>,
    sample: bool,
    ide_mode: bool,
) {
    let c = theme.colors;
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing = vec2(14.0, 0.0);
        ui.add_space(4.0);
        if let Some(state) = state {
            if let Some(branch) = &state.branch {
                ui.label(
                    RichText::new(branch)
                        .font(font_regular(theme.text.meta))
                        .color(c.text_muted),
                );
            }
            let running = state
                .sessions
                .iter()
                .filter(|row| row.status == SessionStatus::Running)
                .count();
            if running > 0 {
                ui.label(
                    RichText::new(format!("{running} running"))
                        .font(font_regular(theme.text.meta))
                        .color(c.text_muted),
                );
            }
            let (label, colour) = if sample {
                ("Index synced", c.ok)
            } else {
                match &state.connection {
                    PortConnection::Connecting => ("Connecting", c.text_muted),
                    PortConnection::Connected { .. } => ("Connected", c.ok),
                    PortConnection::Failed { .. } => ("Daemon failed", c.error),
                }
            };
            ui.label(
                RichText::new(label)
                    .font(font_regular(theme.text.meta))
                    .color(colour),
            );
        } else if sample {
            ui.label(
                RichText::new("main")
                    .font(font_regular(theme.text.meta))
                    .color(c.text_muted),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(4.0);
            ui.label(
                RichText::new("Forge 0.1")
                    .font(font_regular(theme.text.meta))
                    .color(c.text_muted),
            );
            if sample && ide_mode {
                ui.label(
                    RichText::new("Remote · 1 phone")
                        .font(font_regular(theme.text.meta))
                        .color(c.text_muted),
                );
            }
            ui.label(
                RichText::new("Terminal")
                    .font(font_regular(theme.text.meta))
                    .color(c.text_disabled),
            );
        });
    });
}
