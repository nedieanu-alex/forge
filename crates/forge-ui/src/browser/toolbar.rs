use egui::{CornerRadius, CursorIcon, RichText, Sense, Stroke, StrokeKind, Ui, vec2};
use forge_core::browser::{Control, DevicePreset, HttpUrl, TabId};
use forge_core::ipc_browser::HistoryStep;

use super::{BrowserAction, BrowserOutput, BrowserPane, BrowserTabSegment};
use crate::icons::{self, Icon};
use crate::theme::{Theme, font_regular};

pub fn display_url(url: &str) -> &str {
    if url.starts_with("about:blank") {
        ""
    } else {
        url
    }
}

pub fn typed_address(text: &str) -> Option<HttpUrl> {
    let text = text.trim();
    if text.is_empty() || text.contains(char::is_whitespace) {
        return None;
    }
    if text.contains("://") {
        return HttpUrl::new(text).ok();
    }
    let local = ["localhost", "127.0.0.1", "[::1]"].iter().any(|host| {
        text.strip_prefix(host)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
    });
    let scheme = if local { "http" } else { "https" };
    HttpUrl::new(format!("{scheme}://{text}")).ok()
}

fn history_button(
    ui: &mut Ui,
    theme: &Theme,
    tab: TabId,
    icon: Icon,
    step: HistoryStep,
    enabled: bool,
    out: &mut BrowserOutput,
) {
    let c = theme.colors;
    let size = theme.sizes.icon_button;
    let rect = egui::Rect::from_min_size(
        egui::pos2(ui.cursor().left(), ui.max_rect().center().y - size / 2.0),
        vec2(size, size),
    );
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(
        rect,
        ui.scope_id().with(("browser_history", tab, step)),
        sense,
    );
    let hovered = enabled && response.hovered();
    if hovered {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme.radii.r7), c.hover);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let tint = if !enabled {
        c.text_disabled
    } else if hovered {
        c.text_strong
    } else {
        c.text_muted
    };
    icon.paint(
        ui,
        egui::Rect::from_center_size(rect.center(), vec2(theme.space.s16, theme.space.s16)),
        tint,
    );
    if enabled && response.clicked() {
        out.actions.push(BrowserAction::History { tab, step });
    }
    ui.allocate_rect(rect, Sense::hover());
}

fn device_label(preset: DevicePreset) -> &'static str {
    match preset {
        DevicePreset::Desktop => "Desktop",
        DevicePreset::Laptop => "Laptop",
        DevicePreset::Tablet => "Tablet",
        DevicePreset::Phone => "Phone",
    }
}

fn device_segmented(
    ui: &mut Ui,
    theme: &Theme,
    tab: forge_core::browser::TabId,
    active: DevicePreset,
    out: &mut BrowserOutput,
) {
    let c = theme.colors;
    let frame = theme.space.s2;
    let height = theme.sizes.button;
    let font = font_regular(theme.text.small);
    let mut widths = [0.0; DevicePreset::ALL.len()];
    for (index, preset) in DevicePreset::ALL.into_iter().enumerate() {
        let galley = ui.painter().layout_no_wrap(
            device_label(preset).to_owned(),
            font.clone(),
            c.text_muted,
        );
        widths[index] = galley.size().x + theme.space.s10 * 2.0;
    }
    let outer_width = widths.iter().sum::<f32>() + frame * 2.0;
    let outer = egui::Rect::from_min_size(
        egui::pos2(ui.cursor().left(), ui.max_rect().center().y - height / 2.0),
        vec2(outer_width, height),
    );
    ui.painter().rect(
        outer,
        CornerRadius::same(theme.radii.r8),
        c.seg_bg,
        Stroke::new(1.0, c.border_strong),
        StrokeKind::Inside,
    );
    let mut x = outer.left() + frame;
    let item_height = height - frame * 2.0;
    for (index, preset) in DevicePreset::ALL.into_iter().enumerate() {
        let rect = egui::Rect::from_min_size(
            egui::pos2(x, outer.center().y - item_height / 2.0),
            vec2(widths[index], item_height),
        );
        x += widths[index];
        let selected = preset == active;
        let response = ui.interact(
            rect,
            ui.scope_id().with(("browser_device", tab, index)),
            Sense::click(),
        );
        if response.clicked() && !selected {
            out.actions.push(BrowserAction::SetDevice { tab, preset });
        }
        if selected {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(theme.radii.r6), c.border_strong);
        } else if response.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(theme.radii.r6), c.hover);
        }
        let color = if selected {
            c.text_strong
        } else {
            c.text_muted
        };
        let galley =
            ui.painter()
                .layout_no_wrap(device_label(preset).to_owned(), font.clone(), color);
        ui.painter().galley(
            egui::pos2(
                rect.center().x - galley.size().x / 2.0,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            color,
        );
    }
    ui.allocate_rect(outer, Sense::hover());
}

pub fn show_toolbar(ui: &mut Ui, theme: &Theme, pane: &mut BrowserPane, out: &mut BrowserOutput) {
    let c = theme.colors;
    let Some(tab) = pane.selected_tab() else {
        ui.add_space(theme.space.s14);
        ui.label(
            RichText::new("No browser tab in this view")
                .font(font_regular(theme.text.dense))
                .color(c.text_muted),
        );
        return;
    };
    ui.add_space(theme.space.s10);

    let editable = pane.segment == BrowserTabSegment::User || tab.control == Control::User;
    let can_back = pane.can_back.get(&tab.id).copied().unwrap_or(true);
    history_button(
        ui,
        theme,
        tab.id,
        icons::BACK,
        HistoryStep::Back,
        editable && can_back,
        out,
    );
    history_button(
        ui,
        theme,
        tab.id,
        icons::FORWARD,
        HistoryStep::Forward,
        editable,
        out,
    );
    history_button(
        ui,
        theme,
        tab.id,
        icons::RELOAD,
        HistoryStep::Reload,
        editable,
        out,
    );
    ui.add_space(theme.space.s8);

    let shown_url = display_url(&tab.url).to_owned();
    let address_width = (ui.available_width() - theme.sizes.right_panel + theme.sizes.icon_button)
        .max(theme.sizes.explorer);
    let address_rect = egui::Rect::from_min_size(
        egui::pos2(
            ui.cursor().left(),
            ui.max_rect().center().y - theme.sizes.browser_address / 2.0,
        ),
        vec2(address_width, theme.sizes.browser_address),
    );
    ui.painter().rect(
        address_rect,
        CornerRadius::same(theme.radii.r8),
        c.surface,
        Stroke::new(1.0, c.border_strong),
        StrokeKind::Inside,
    );
    if editable {
        let edit_id = ui.make_persistent_id(("browser_address", tab.id));
        let editing = ui.memory(|memory| memory.has_focus(edit_id));
        if pane.address_tab != Some(tab.id) || (pane.address_url != shown_url && !editing) {
            pane.address_tab = Some(tab.id);
            pane.address_url.clone_from(&shown_url);
            pane.address_draft.clone_from(&shown_url);
        }
        let text_rect = address_rect.shrink2(vec2(theme.space.s12, 0.0));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(text_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let edit = egui::TextEdit::singleline(&mut pane.address_draft)
            .id(edit_id)
            .hint_text("Type an address")
            .desired_width(text_rect.width())
            .frame(egui::Frame::NONE)
            .font(egui::TextStyle::Monospace)
            .text_color(c.text_2);
        let response = child.add(edit);
        if response.lost_focus() && child.input(|input| input.key_pressed(egui::Key::Enter)) {
            match typed_address(&pane.address_draft) {
                Some(url) => {
                    pane.blocked_notice = None;
                    out.actions
                        .push(BrowserAction::Navigate { tab: tab.id, url });
                }
                None => {
                    pane.blocked_notice = Some(
                        "That address is blocked. Browser tabs allow only http:// and https://."
                            .to_owned(),
                    );
                }
            }
        }
    } else {
        let font = egui::FontId::monospace(theme.text.dense);
        let galley = ui.painter().layout_no_wrap(shown_url, font, c.text_2);
        let y = address_rect.center().y - galley.size().y / 2.0;
        ui.painter().galley(
            egui::pos2(address_rect.left() + theme.space.s12, y),
            galley,
            c.text_2,
        );
    }
    ui.allocate_rect(address_rect, Sense::hover());
    ui.add_space(theme.space.s10);

    device_segmented(ui, theme, tab.id, tab.device, out);
}
