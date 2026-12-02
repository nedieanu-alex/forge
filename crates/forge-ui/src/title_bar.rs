//! The 40 px title bar: logo, app switch, project menu placeholder.

use egui::{Frame, Image, Margin, Panel, Rect, Stroke, Ui};

use crate::shell::AppKind;
use crate::theme::Theme;

/// Where the title bar's interactive parts ended up this frame.
#[derive(Clone, Copy, Debug)]
pub struct TitleBarOutput {
    /// The whole bar.
    pub rect: Rect,
    /// One rect per app switch item, in `AppKind::ALL` order.
    pub app_rects: [Rect; 3],
}

/// Show the title bar and let the user switch the active app.
pub fn title_bar(ui: &mut Ui, theme: &Theme, app: &mut AppKind) -> TitleBarOutput {
    let c = theme.colors;
    let frame = Frame::new()
        .fill(c.panel)
        .inner_margin(Margin::symmetric(theme.space.s10 as i8, 0));
    let mut app_rects = [Rect::NOTHING; 3];
    let response = Panel::top("forge_title_bar")
        .exact_size(theme.sizes.title_bar)
        .show_separator_line(false)
        .frame(frame)
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = theme.space.s8;
                ui.add(
                    Image::from_bytes(
                        "bytes://forge-logo-titlebar.svg",
                        include_bytes!("../../../design/logo/forge-logo-titlebar.svg").as_slice(),
                    )
                    .fit_to_exact_size(egui::vec2(20.0, 20.0)),
                );
                for (slot, kind) in app_rects.iter_mut().zip(AppKind::ALL) {
                    let r = ui.selectable_label(*app == kind, kind.label());
                    *slot = r.rect;
                    if r.clicked() {
                        *app = kind;
                    }
                }
                ui.add_enabled(false, egui::Button::new("No project"));
            });
        });
    let rect = response.response.rect;
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, c.border),
    );
    TitleBarOutput { rect, app_rects }
}
