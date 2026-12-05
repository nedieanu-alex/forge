use egui::{Rect, RichText, Sense, Ui, vec2};
use forge_core::ipc_repo::{DiffSide, FileDiff, HunkRef};

use crate::drive::AgentControl;
use crate::ide::paint;
use crate::theme::{Theme, font_medium};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffAction {
    Stage(HunkRef),
    Unstage(HunkRef),
    /// Discard this unstaged hunk after confirmation.
    Discard(HunkRef),
}

fn hunk_ref(diff: &FileDiff, hash: &str) -> HunkRef {
    HunkRef {
        path: diff.path.clone(),
        side: diff.side,
        hash: hash.to_owned(),
    }
}

fn discard_button(ui: &mut Ui, theme: &Theme, hash: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        vec2(theme.sizes.sidebar_action, theme.sizes.sidebar_action),
        Sense::click(),
    );
    AgentControl::button(format!("scm.hunk.discard:{hash}"), "Discard hunk")
        .action("repo.discard")
        .protected()
        .attach(ui, &response);
    if response.hovered() {
        ui.painter().rect_filled(
            rect,
            egui::CornerRadius::same(theme.radii.r6),
            theme.colors.hover_strong,
        );
    }
    paint::circular_arrow(
        ui,
        Rect::from_center_size(
            rect.center(),
            vec2(theme.sizes.icon_small, theme.sizes.icon_small),
        ),
        if response.hovered() {
            theme.colors.text
        } else {
            theme.colors.text_muted
        },
        false,
    );
    response.clicked()
}

/// Render one file diff. The caller owns the mutation confirmation flow and IPC.
pub fn show_diff(ui: &mut Ui, theme: &Theme, diff: &FileDiff) -> Vec<DiffAction> {
    let mut actions = Vec::new();
    if diff.binary {
        ui.label(
            RichText::new("Binary file — no textual diff")
                .color(theme.colors.text_muted)
                .size(theme.text.small),
        );
        return actions;
    }
    if diff.hunks.is_empty() {
        let empty = if diff.side == DiffSide::Unstaged {
            "No unstaged textual changes"
        } else {
            "No staged textual changes"
        };
        ui.label(
            RichText::new(empty)
                .color(theme.colors.text_muted)
                .size(theme.text.small),
        );
        return actions;
    }
    for hunk in &diff.hunks {
        ui.add_space(theme.space.s6);
        egui::Frame::new()
            .fill(theme.colors.surface)
            .stroke(egui::Stroke::new(1.0, theme.colors.border))
            .corner_radius(theme.radii.r6)
            .inner_margin(egui::Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&hunk.header)
                            .family(egui::FontFamily::Monospace)
                            .color(theme.colors.text_muted)
                            .size(theme.text.meta),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if diff.side == DiffSide::Unstaged {
                            if discard_button(ui, theme, &hunk.hash) {
                                actions.push(DiffAction::Discard(hunk_ref(diff, &hunk.hash)));
                            }
                            let stage = ui.small_button("Stage").on_hover_text("Stage hunk");
                            AgentControl::button(
                                format!("scm.hunk.stage:{}", hunk.hash),
                                "Stage hunk",
                            )
                            .action("repo.stage")
                            .attach(ui, &stage);
                            if stage.clicked() {
                                actions.push(DiffAction::Stage(hunk_ref(diff, &hunk.hash)));
                            }
                        } else {
                            let unstage = ui.small_button("Unstage").on_hover_text("Unstage hunk");
                            AgentControl::button(
                                format!("scm.hunk.unstage:{}", hunk.hash),
                                "Unstage hunk",
                            )
                            .action("repo.unstage")
                            .attach(ui, &unstage);
                            if unstage.clicked() {
                                actions.push(DiffAction::Unstage(hunk_ref(diff, &hunk.hash)));
                            }
                        }
                    });
                });
            });
        egui::Frame::new()
            .fill(theme.colors.bg)
            .stroke(egui::Stroke::new(1.0, theme.colors.border))
            .corner_radius(theme.radii.r6)
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                for line in &hunk.lines {
                    let color = match line.as_bytes().first() {
                        Some(b'+') => theme.colors.ok,
                        Some(b'-') => theme.colors.error,
                        Some(b'@') => theme.colors.review,
                        _ => theme.colors.text_2,
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(line.trim_end())
                                .family(egui::FontFamily::Monospace)
                                .color(color)
                                .size(theme.text.meta),
                        )
                        .wrap_mode(egui::TextWrapMode::Extend),
                    );
                }
            });
    }
    ui.add_space(theme.space.s4);
    ui.label(
        RichText::new(if diff.side == DiffSide::Unstaged {
            "Unstaged diff"
        } else {
            "Staged diff"
        })
        .font(font_medium(theme.text.micro))
        .color(theme.colors.text_muted),
    );
    actions
}
