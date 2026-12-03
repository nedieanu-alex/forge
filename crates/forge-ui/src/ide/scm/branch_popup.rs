//! Inline branch picker for the source-control panel.

use egui::{RichText, Ui};
use forge_core::ipc_repo::BranchList;

use crate::theme::Theme;

/// Mutable branch-picker state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BranchPopupState {
    /// Whether the inline picker is open.
    pub open: bool,
    /// Branch filter text.
    pub filter: String,
    /// New branch name.
    pub create: String,
}

/// What the picker asks the panel to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchAction {
    /// Switch to this branch.
    Switch(String),
    /// Create this branch at HEAD.
    Create(String),
    /// Close the picker.
    Close,
}

/// Draw the inline branch picker. It is a panel section rather than a modal so the canvas
/// empty/refusal banner can stay visible underneath it.
pub fn show_branch_popup(
    ui: &mut Ui,
    theme: &Theme,
    state: &mut BranchPopupState,
    branches: Option<&BranchList>,
) -> Vec<BranchAction> {
    let mut actions = Vec::new();
    egui::Frame::new()
        .fill(theme.colors.surface)
        .stroke(egui::Stroke::new(1.0, theme.colors.border_strong))
        .corner_radius(theme.radii.r8)
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Branches")
                        .color(theme.colors.text)
                        .size(theme.text.small),
                );
                if ui.small_button("×").clicked() {
                    actions.push(BranchAction::Close);
                }
            });
            ui.add(
                egui::TextEdit::singleline(&mut state.filter)
                    .hint_text("Filter branches")
                    .desired_width(f32::INFINITY),
            );
            if let Some(branches) = branches {
                let filter = state.filter.to_lowercase();
                for name in branches
                    .branches
                    .iter()
                    .filter(|name| filter.is_empty() || name.to_lowercase().contains(&filter))
                {
                    let current = branches.current.as_deref() == Some(name.as_str());
                    let label = if current {
                        format!("● {name}")
                    } else {
                        format!("  {name}")
                    };
                    if ui.selectable_label(current, label).clicked() && !current {
                        actions.push(BranchAction::Switch(name.clone()));
                    }
                }
            } else {
                ui.label(
                    RichText::new("Loading branches…")
                        .color(theme.colors.text_muted)
                        .size(theme.text.small),
                );
            }
            ui.add_space(theme.space.s4);
            ui.label(
                RichText::new("Create branch from here")
                    .color(theme.colors.text_muted)
                    .size(theme.text.meta),
            );
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.create)
                        .hint_text("branch-name")
                        .desired_width(120.0),
                );
                if ui
                    .add_enabled(!state.create.trim().is_empty(), egui::Button::new("Create"))
                    .clicked()
                {
                    actions.push(BranchAction::Create(state.create.trim().to_owned()));
                }
            });
        });
    actions
}
