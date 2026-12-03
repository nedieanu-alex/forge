//! The Heads panel. M3 has no Hydra: the real app always shows the empty state.

use egui::{RichText, Ui};

use crate::theme::Theme;

/// Draw the heads panel body. Returns nothing; there is no interaction in M3.
pub fn show_heads_panel(ui: &mut Ui, theme: &Theme, sample_mode: bool) {
    let c = theme.colors;
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.label(
            RichText::new("Heads")
                .font(crate::theme::font_semibold(theme.text.dense))
                .color(c.text),
        );
        if !sample_mode {
            ui.label(
                RichText::new("none")
                    .size(theme.text.meta)
                    .color(c.text_muted),
            );
        }
    });
    if sample_mode {
        return;
    }
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new("No heads yet.")
                .size(theme.text.dense)
                .color(c.text_muted),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new("When a Hydra pair is on,\nthe lead spawns them here.")
                .size(theme.text.small)
                .color(c.text_disabled),
        );
    });
}

/// The heads panel's empty-state copy, so tests can pin it.
pub const HEADS_EMPTY_TITLE: &str = "No heads yet.";
