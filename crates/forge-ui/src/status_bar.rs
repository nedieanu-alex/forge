//! The 24 px status bar: branch, running count and daemon link state; Terminal and version.

use egui::{RichText, Ui, vec2};

use crate::agent::port::PortConnection;
use crate::agent::state::{AgentState, running_count_including_heads};
use crate::index_chip::{IndexAction, show_index_chip};
use crate::theme::{Theme, font_regular};

/// Draw the status bar contents into its 24 px strip.
pub fn show_status_bar(
    ui: &mut Ui,
    theme: &Theme,
    state: Option<&AgentState>,
    sample: bool,
    ide_mode: bool,
    force_index_popup: bool,
) -> Option<IndexAction> {
    let c = theme.colors;
    let mut index_action = None;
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
            let running = running_count_including_heads(state);
            if running > 0 {
                ui.label(
                    RichText::new(format!("{running} running"))
                        .font(font_regular(theme.text.meta))
                        .color(c.text_muted),
                );
            }
            // The index chip replaces the sample's static "Index synced" in both modes;
            // a failed daemon link is the one state that matters more than indexing.
            if matches!(state.connection, PortConnection::Failed { .. }) && !sample {
                ui.label(
                    RichText::new("Daemon failed")
                        .font(font_regular(theme.text.meta))
                        .color(c.error),
                );
            } else {
                index_action = show_index_chip(
                    ui,
                    theme,
                    &state.index,
                    state.project.as_ref().map(|project| project.id),
                    force_index_popup,
                );
            }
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
    index_action
}
