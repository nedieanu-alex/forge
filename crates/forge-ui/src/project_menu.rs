//! The project switcher popup (`design/canvases/ProjectMenu.dc.html`).
//!
//! Only "No project" works today, so it is the one active item. Everything else is shown
//! disabled until the project system exists. The canvas's sample project names are not shipped.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::epaint::Shadow;
use egui::text::{LayoutJob, TextFormat};
use egui::{
    CornerRadius, CursorIcon, Frame, Galley, Margin, Popup, PopupCloseBehavior, Rect, Response,
    Role, Sense, Stroke, Ui, WidgetInfo, vec2,
};

use crate::copy;
use crate::theme::{Theme, font_regular, font_semibold};

/// Total popup width: the canvas card is 340 px minus 16 px of page padding on each side.
const MENU_WIDTH: f32 = 308.0;

/// Whether a menu row does something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemState {
    /// The current choice (highlighted).
    Active,
    /// Clickable.
    Enabled,
    /// Not built yet: shown dimmed and ignores input.
    Disabled,
}

/// One row of the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    /// Small caps header.
    Header(&'static str),
    /// A row with an optional right-aligned hint.
    Item {
        label: &'static str,
        hint: Option<&'static str>,
        state: ItemState,
    },
    /// A 1 px divider.
    Divider,
}

/// The menu, top to bottom.
pub const ENTRIES: &[Entry] = &[
    Entry::Header(copy::MENU_HEADER),
    Entry::Item {
        label: copy::PROJECT_NONE,
        hint: Some(copy::PROJECT_NONE_HINT),
        state: ItemState::Active,
    },
    Entry::Divider,
    Entry::Item {
        label: copy::MENU_OPEN_FOLDER,
        hint: None,
        state: ItemState::Enabled,
    },
    Entry::Item {
        label: copy::MENU_CLONE,
        hint: None,
        state: ItemState::Disabled,
    },
    Entry::Item {
        label: copy::MENU_NEW_PROJECT,
        hint: Some(copy::MENU_NEW_PROJECT_HINT),
        state: ItemState::Disabled,
    },
    Entry::Divider,
    Entry::Item {
        label: copy::MENU_LINK_SEO,
        hint: None,
        state: ItemState::Disabled,
    },
];

static OPEN_FOLDER_CLICKED: AtomicBool = AtomicBool::new(false);

/// Most projects listed under "Switch project".
pub const MAX_RECENT: usize = 8;

/// One known project row in the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentProject {
    /// Display name.
    pub name: String,
    /// Project folder.
    pub root: std::path::PathBuf,
    /// The open project.
    pub active: bool,
}

fn pick_id() -> egui::Id {
    egui::Id::unique("forge-project-menu-pick")
}

/// Take the recent project the user picked, once. The shell polls this after the title bar.
pub fn take_project_pick(ctx: &egui::Context) -> Option<std::path::PathBuf> {
    ctx.data_mut(|data| data.remove_temp::<std::path::PathBuf>(pick_id()))
}

/// A short folder hint for the right edge of a row: the path, or its tail when long.
pub fn root_hint(root: &std::path::Path) -> String {
    const MAX: usize = 28;
    let full = root.display().to_string();
    let count = full.chars().count();
    if count <= MAX {
        return full;
    }
    let tail: String = full.chars().skip(count - (MAX - 1)).collect();
    format!("\u{2026}{tail}")
}

/// Take the "Open folder…" click, once. The shell polls this after the title bar.
pub fn take_open_folder_click(_ctx: &egui::Context) -> bool {
    OPEN_FOLDER_CLICKED.swap(false, Ordering::SeqCst)
}

/// Is the project menu open for this button?
pub fn is_open(button: &Response) -> bool {
    Popup::is_id_open(&button.ctx, Popup::default_response_id(button))
}

/// Toggle the popup when `button` was clicked and show it while open. Closes on a click outside
/// and on Escape.
pub fn show(button: &Response, theme: &Theme, recent: &[RecentProject]) {
    let c = theme.colors;
    let frame = Frame::new()
        .fill(c.surface_2)
        .stroke(Stroke::new(1.0, c.border_strong))
        .corner_radius(CornerRadius::same(theme.radii.r10))
        .inner_margin(Margin::same(theme.space.s6 as i8))
        .shadow(Shadow {
            offset: [0, 12],
            blur: 32,
            spread: 0,
            color: c.shadow,
        });
    let mut close = false;
    Popup::menu(button)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .gap(theme.space.s4)
        .frame(frame)
        .width(MENU_WIDTH)
        .show(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            ui.set_width(MENU_WIDTH - 2.0 * (theme.space.s6 + 1.0));
            let any_active = recent.iter().any(|project| project.active);
            for (index, entry) in ENTRIES.iter().enumerate() {
                match *entry {
                    Entry::Header(text) => {
                        header(ui, theme, text);
                        // Known projects sit between the header and "No project", as in
                        // the canvas.
                        for project in recent.iter().take(MAX_RECENT) {
                            let hint = root_hint(&project.root);
                            let state = if project.active {
                                ItemState::Active
                            } else {
                                ItemState::Enabled
                            };
                            let response = item(ui, theme, &project.name, Some(&hint), state);
                            let response =
                                response.on_hover_text(project.root.display().to_string());
                            if response.clicked() {
                                if !project.active {
                                    let root = project.root.clone();
                                    ui.ctx().data_mut(|data| data.insert_temp(pick_id(), root));
                                }
                                close = true;
                            }
                        }
                    }
                    Entry::Divider => divider(ui, theme),
                    // "No project" is the current choice only when no project is open; closing
                    // an open project is not built, so it is not offered then.
                    Entry::Item { label, hint, .. } if index == 1 && any_active => {
                        item(ui, theme, label, hint, ItemState::Disabled);
                    }
                    Entry::Item { label, hint, state } => {
                        if item(ui, theme, label, hint, state).clicked() {
                            if label == copy::MENU_OPEN_FOLDER && state == ItemState::Enabled {
                                OPEN_FOLDER_CLICKED.store(true, Ordering::SeqCst);
                            }
                            close = true;
                        }
                    }
                }
            }
        });
    if close {
        Popup::close_id(&button.ctx, Popup::default_response_id(button));
    }
}

fn galley(ui: &Ui, text: &str, font: egui::FontId, color: egui::Color32) -> Arc<Galley> {
    ui.painter().layout_no_wrap(text.to_owned(), font, color)
}

fn header(ui: &mut Ui, theme: &Theme, text: &str) {
    let c = theme.colors;
    let size = theme.text.micro;
    let mut job = LayoutJob::default();
    job.append(
        text,
        0.0,
        TextFormat {
            font_id: font_semibold(size),
            color: c.text_muted,
            extra_letter_spacing: size * 0.07,
            ..Default::default()
        },
    );
    let g = ui.painter().layout_job(job);
    let height = 6.0 + (size * theme.text.line).round() + 4.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    if ui.is_rect_visible(rect) {
        let pos = egui::pos2(rect.left() + 10.0, rect.top() + 6.0);
        ui.painter().galley(pos, g, c.text_muted);
    }
}

fn divider(ui: &mut Ui, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), 1.0 + 2.0 * theme.space.s6),
        Sense::hover(),
    );
    if ui.is_rect_visible(rect) {
        let line = Rect::from_min_max(
            egui::pos2(rect.left() + theme.space.s4, rect.top() + theme.space.s6),
            egui::pos2(
                rect.right() - theme.space.s4,
                rect.top() + theme.space.s6 + 1.0,
            ),
        );
        ui.painter()
            .rect_filled(line, 0.0, theme.colors.border_strong);
    }
}

fn item(ui: &mut Ui, theme: &Theme, label: &str, hint: Option<&str>, state: ItemState) -> Response {
    let c = theme.colors;
    let t = theme.text;
    let height = (t.dense * t.line + 2.0 * 7.0).round();
    let enabled = state != ItemState::Disabled;
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let (bg, fg, hint_color) = item_colors(&c, state, response.hovered());
    let painter = ui.painter();
    if let Some(bg) = bg {
        painter.rect_filled(rect, CornerRadius::same(theme.radii.r7), bg);
    }
    let label_galley = galley(ui, label, font_regular(t.dense), fg);
    let pos = egui::pos2(
        rect.left() + 10.0,
        rect.center().y - label_galley.size().y / 2.0,
    );
    ui.painter().galley(pos, label_galley, fg);
    if let Some(hint) = hint {
        let g = galley(ui, hint, font_regular(t.micro), hint_color);
        let pos = egui::pos2(
            rect.right() - 10.0 - g.size().x,
            rect.center().y - g.size().y / 2.0,
        );
        ui.painter().galley(pos, g, hint_color);
    }
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Row colours as (background, label, hint). The hint is `text_muted` in every live
/// state, as in `ProjectMenu.dc.html`.
fn item_colors(
    c: &crate::theme::Colors,
    state: ItemState,
    hovered: bool,
) -> (Option<egui::Color32>, egui::Color32, egui::Color32) {
    match state {
        ItemState::Active => (Some(c.border_strong), c.text_strong, c.text_muted),
        ItemState::Enabled if hovered => (Some(c.hover_strong), c.text_strong, c.text_muted),
        ItemState::Enabled => (None, c.text_2, c.text_muted),
        ItemState::Disabled => (None, c.text_disabled, c.text_disabled),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_row_hint_is_text_muted_not_text_2() {
        let c = Theme::forge_dark().colors;
        let (bg, fg, hint) = item_colors(&c, ItemState::Active, false);
        assert_eq!(hint, c.text_muted);
        assert_ne!(hint, c.text_2);
        assert_eq!(bg, Some(c.border_strong));
        assert_eq!(fg, c.text_strong);
    }

    #[test]
    fn other_states_keep_their_colours() {
        let c = Theme::forge_dark().colors;
        assert_eq!(
            item_colors(&c, ItemState::Enabled, false),
            (None, c.text_2, c.text_muted)
        );
        assert_eq!(
            item_colors(&c, ItemState::Enabled, true),
            (Some(c.hover_strong), c.text_strong, c.text_muted)
        );
        assert_eq!(
            item_colors(&c, ItemState::Disabled, false),
            (None, c.text_disabled, c.text_disabled)
        );
    }
}
