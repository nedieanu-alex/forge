use egui::{Color32, RichText, Stroke, Ui};

use forge_core::hydra::HeadDiff;

use crate::drive::AgentControl;
use crate::theme::{Theme, font_regular, font_semibold};

#[derive(Clone, Debug)]
pub struct DiffViewState {
    diff: HeadDiff,
    selected: usize,
    role: Option<String>,
    branch: Option<String>,
}

impl DiffViewState {
    pub fn new(diff: HeadDiff) -> Self {
        Self {
            diff,
            selected: 0,
            role: None,
            branch: None,
        }
    }

    /// Add the head row metadata the diff reply itself does not carry.
    pub fn with_head_row(mut self, row: &forge_core::hydra::HeadRow) -> Self {
        self.role = Some(row.role.as_str().to_owned());
        self.branch = row.branch.clone();
        self
    }

    pub fn files(&self) -> &[forge_core::hydra::HeadDiffFile] {
        &self.diff.files
    }

    pub fn patch(&self) -> &str {
        &self.diff.patch
    }

    /// Whether the daemon capped the patch.
    pub fn truncated(&self) -> bool {
        self.diff.truncated
    }

    pub fn head(&self) -> forge_core::hydra::HeadId {
        self.diff.head
    }
}

fn patch_colour(line: &str, theme: &Theme) -> Color32 {
    let c = theme.colors;
    if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff --git") {
        c.text_muted
    } else if line.starts_with("@@") {
        c.review
    } else if line.starts_with('+') {
        c.ok
    } else if line.starts_with('-') {
        c.error
    } else {
        c.text_2
    }
}

/// Draw the read-only diff. Returns true when Back was clicked.
pub fn show_diff_view(ui: &mut Ui, theme: &Theme, view: &mut DiffViewState) -> bool {
    let c = theme.colors;
    let mut close = false;
    ui.add_space(theme.space.s6);
    ui.horizontal(|ui| {
        ui.add_space(theme.space.s18);
        let back = ui.add(
            egui::Button::new(
                RichText::new("← Back")
                    .font(font_regular(theme.text.meta))
                    .color(c.text_muted),
            )
            .fill(Color32::TRANSPARENT)
            .stroke(egui::Stroke::NONE),
        );
        AgentControl::button(format!("head.diff.back:{}", view.diff.head.0), "Back")
            .attach(ui, &back);
        if back.clicked() {
            close = true;
        }
        let mut title = format!("Head {}", view.diff.head.0);
        if let Some(role) = &view.role {
            title.push_str(" · ");
            title.push_str(role);
        }
        if let Some(branch) = &view.branch {
            title.push_str(" · ");
            title.push_str(branch);
        }
        ui.label(
            RichText::new(title)
                .font(font_semibold(theme.text.dense))
                .color(c.text),
        );
        ui.label(
            RichText::new("Read only. The lead merges.")
                .font(font_regular(theme.text.meta))
                .color(c.text_muted),
        );
    });
    ui.add_space(theme.space.s4);
    let body = egui::Rect::from_min_max(
        ui.cursor().min + egui::vec2(theme.space.s18, 0.0),
        ui.max_rect().max,
    );
    let left_width = (body.width() * 0.28).clamp(130.0, 190.0);
    let files_rect = egui::Rect::from_min_max(
        body.min,
        egui::pos2(body.left() + left_width, body.bottom()),
    );
    let patch_rect = egui::Rect::from_min_max(
        egui::pos2(files_rect.right() + theme.space.s12, body.top()),
        body.max,
    );
    ui.painter().vline(
        files_rect.right() + theme.space.s6,
        body.y_range(),
        Stroke::new(1.0, c.border),
    );

    let mut files_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(files_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    files_ui.shrink_clip_rect(files_rect);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(&mut files_ui, |ui| {
            for (index, file) in view.diff.files.iter().enumerate() {
                let active = index == view.selected;
                let fill = if active {
                    c.selected
                } else {
                    Color32::TRANSPARENT
                };
                let response = egui::Frame::new()
                    .fill(fill)
                    .corner_radius(egui::CornerRadius::same(theme.radii.r6))
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&file.path)
                                    .font(font_regular(theme.text.meta))
                                    .color(if active { c.text } else { c.text_2 }),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(format!("−{}", file.removed))
                                            .font(font_regular(theme.text.micro))
                                            .color(c.error),
                                    );
                                    ui.label(
                                        RichText::new(format!("+{}", file.added))
                                            .font(font_regular(theme.text.micro))
                                            .color(c.ok),
                                    );
                                },
                            );
                        });
                    })
                    .response
                    .interact(egui::Sense::click());
                AgentControl::row(
                    format!(
                        "head.diff.file:{}",
                        crate::ide::agent_id::fnv_hex(file.path.as_bytes())
                    ),
                    file.path.as_str(),
                )
                .selected(active)
                .attach(ui, &response);
                if response.clicked() {
                    view.selected = index;
                }
            }
        });

    let mut patch_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(patch_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    patch_ui.shrink_clip_rect(patch_rect);
    egui::ScrollArea::both()
        .id_salt(("head-diff", view.diff.head))
        .auto_shrink([false, false])
        .show(&mut patch_ui, |ui| {
            if view.diff.truncated {
                ui.label(
                    RichText::new("Diff too large; open the folder for the full diff.")
                        .font(font_regular(theme.text.small))
                        .color(c.warn),
                );
                ui.add_space(theme.space.s6);
            }
            for line in view.diff.patch.lines() {
                ui.label(
                    RichText::new(line)
                        .monospace()
                        .size(theme.text.micro)
                        .color(patch_colour(line, theme)),
                );
            }
        });
    close
}
