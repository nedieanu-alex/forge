use std::path::Path;

use egui::{Align2, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::drive::AgentControl;
use crate::editor::breadcrumbs::show_breadcrumbs;
use crate::editor::document::OpenError;
use crate::editor::state::Editor;
use crate::editor::view::{EditorOutput, EditorView};
use crate::ide::agent_id::path_hex;
use crate::theme::Theme;

#[derive(Debug, Default)]
pub struct TabsOutput {
    pub editor: EditorOutput,
    pub activated: Option<usize>,
    /// Close was requested for this index. Dirty-buffer confirmation belongs to the shell.
    pub close_requested: Option<usize>,
}

/// Open editor tabs. Documents stay in the UI process, so keystrokes have no IPC.
pub struct Tabs {
    editors: Vec<Editor>,
    active: usize,
}

impl Tabs {
    pub fn new() -> Self {
        Self {
            editors: Vec::new(),
            active: 0,
        }
    }

    /// Open a file or focus its existing tab. Returns the tab index.
    pub fn open(&mut self, path: impl AsRef<Path>) -> Result<usize, OpenError> {
        let path = path.as_ref();
        if let Some(index) = self
            .editors
            .iter()
            .position(|e| e.document().path() == path)
        {
            self.active = index;
            return Ok(index);
        }
        let editor = Editor::open(path)?;
        self.editors.push(editor);
        self.active = self.editors.len() - 1;
        Ok(self.active)
    }

    /// Insert an already-built editor, useful for new unsaved files and tests.
    pub fn push(&mut self, editor: Editor) -> usize {
        self.editors.push(editor);
        self.active = self.editors.len() - 1;
        self.active
    }

    pub fn active_editor(&mut self) -> Option<&mut Editor> {
        self.editors.get_mut(self.active)
    }

    pub fn active_editor_ref(&self) -> Option<&Editor> {
        self.editors.get(self.active)
    }

    pub fn editor(&self, index: usize) -> Option<&Editor> {
        self.editors.get(index)
    }

    pub fn editor_mut(&mut self, index: usize) -> Option<&mut Editor> {
        self.editors.get_mut(index)
    }

    pub fn len(&self) -> usize {
        self.editors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.editors.is_empty()
    }

    /// Focus the tab for `path` if it is already open.
    pub fn activate_path(&mut self, path: &Path) -> Option<usize> {
        let index = self
            .editors
            .iter()
            .position(|editor| editor.document().path() == path)?;
        self.active = index;
        Some(index)
    }

    pub fn active_path(&self) -> Option<&Path> {
        self.editors
            .get(self.active)
            .map(|editor| editor.document().path())
    }

    pub fn editors(&self) -> &[Editor] {
        &self.editors
    }

    /// Close a tab without prompting. The shell must confirm dirty buffers first.
    pub fn close(&mut self, index: usize) -> Option<Editor> {
        if index >= self.editors.len() {
            return None;
        }
        let editor = self.editors.remove(index);
        if self.active >= self.editors.len() {
            self.active = self.editors.len().saturating_sub(1);
        } else if self.active > index {
            self.active -= 1;
        }
        Some(editor)
    }

    /// Draw tab bar, breadcrumbs and the active editor. `project_root` makes the
    /// breadcrumb relative; pass `None` when no project is open.
    pub fn show(&mut self, ui: &mut Ui, theme: &Theme, project_root: Option<&Path>) -> TabsOutput {
        let mut output = TabsOutput::default();
        if self.editors.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new("Open a file from the Explorer\nCtrl+N new file")
                        .color(theme.colors.text_muted)
                        .size(theme.text.small),
                );
            });
            return output;
        }
        self.tab_strip(ui, theme, project_root, &mut output);
        if let Some(editor) = self.editors.get_mut(self.active) {
            ui.add_space(theme.space.s2);
            let _ = show_breadcrumbs(ui, editor.document().path(), project_root, theme);
            ui.add_space(theme.space.s2);
            output.editor = EditorView::show(ui, editor, theme);
        }
        output
    }

    fn tab_strip(
        &mut self,
        ui: &mut Ui,
        theme: &Theme,
        project_root: Option<&Path>,
        output: &mut TabsOutput,
    ) {
        let c = theme.colors;
        let height = theme.sizes.tab_bar;
        let strip = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), height));
        ui.painter().rect_filled(strip, 0.0, c.panel);
        ui.painter().hline(
            strip.x_range(),
            strip.bottom() - 0.5,
            Stroke::new(1.0, c.border),
        );
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            for index in 0..self.editors.len() {
                let editor = &self.editors[index];
                let name = editor
                    .document()
                    .path()
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "untitled".to_owned());
                let active = index == self.active;
                let fill = if active { c.bg } else { c.panel };
                let text_color = if active { c.text_strong } else { c.text_muted };
                let (rect, response) = ui.allocate_exact_size(
                    vec2((name.len() as f32 * 7.0 + 44.0).max(86.0), height),
                    Sense::click(),
                );
                let hex = path_hex(editor.document().path(), project_root);
                AgentControl::tab(format!("editor.tab:{hex}"), &name)
                    .selected(active)
                    .attach(ui, &response);
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, 0.0, fill);
                painter.line_segment(
                    [rect.right_top(), rect.right_bottom()],
                    Stroke::new(1.0, c.border),
                );
                if active {
                    painter.line_segment(
                        [rect.left_top(), rect.right_top()],
                        Stroke::new(1.0, c.text_strong),
                    );
                }
                painter.text(
                    pos2(rect.left() + theme.space.s12, rect.center().y),
                    Align2::LEFT_CENTER,
                    &name,
                    egui::FontId::proportional(theme.text.small),
                    text_color,
                );
                let close_x = rect.right() - theme.space.s12;
                if editor.document().is_dirty() {
                    painter.circle_filled(pos2(close_x, rect.center().y), 3.0, c.text_2);
                } else {
                    painter.text(
                        pos2(close_x, rect.center().y),
                        Align2::CENTER_CENTER,
                        "×",
                        egui::FontId::proportional(theme.text.small),
                        c.text_muted,
                    );
                }
                if response.clicked() {
                    self.active = index;
                    output.activated = Some(index);
                }
                let close_rect = egui::Rect::from_center_size(
                    pos2(close_x, rect.center().y),
                    vec2(theme.space.s16, theme.space.s16),
                );
                let close = ui.interact(
                    close_rect,
                    ui.scope_id().with(("close-tab", index)),
                    Sense::click(),
                );
                AgentControl::button(format!("editor.tab.close:{hex}"), format!("Close {name}"))
                    .attach(ui, &close);
                if close.clicked() {
                    output.close_requested = Some(index);
                }
            }
        });
    }
}

impl Default for Tabs {
    fn default() -> Self {
        Self::new()
    }
}
