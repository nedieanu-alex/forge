//! Path breadcrumbs above the editor.

use std::path::{Path, PathBuf};

use egui::{RichText, Ui};

use crate::theme::Theme;

/// Draw project-relative path breadcrumbs. Returns a segment prefix when clicked.
pub fn show_breadcrumbs(
    ui: &mut Ui,
    path: &Path,
    project_root: Option<&Path>,
    theme: &Theme,
) -> Option<PathBuf> {
    let display = project_root
        .and_then(|root| path.strip_prefix(root).ok())
        .unwrap_or(path);
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = theme.space.s4;
        let mut prefix = PathBuf::new();
        let count = display.components().count();
        for (index, component) in display.components().enumerate() {
            prefix.push(component.as_os_str());
            let text = component.as_os_str().to_string_lossy();
            if ui
                .link(
                    RichText::new(text)
                        .color(theme.colors.text_muted)
                        .size(theme.text.meta),
                )
                .clicked()
            {
                clicked = Some(prefix.clone());
            }
            if index + 1 < count {
                ui.label(
                    RichText::new("›")
                        .color(theme.colors.text_muted)
                        .size(theme.text.meta),
                );
            }
        }
    });
    clicked
}
