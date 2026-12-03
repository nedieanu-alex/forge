//! Browser toolbar: live/control state, address, device presets and control commands.

use egui::{CornerRadius, RichText, Sense, Stroke, StrokeKind, Ui, vec2};
use forge_core::browser::{Control, ControlCmd, DevicePreset, HttpUrl};

use super::{BrowserAction, BrowserOutput, BrowserPane, BrowserTabSegment};
use crate::theme::{Theme, font_medium, font_regular, font_semibold};

/// Buttons available in one control state. Labels swap while the button positions stay stable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlButtons {
    pub pause_resume: Option<(&'static str, ControlCmd)>,
    pub takeover_handback: Option<(&'static str, ControlCmd)>,
    pub stop: bool,
    pub restart: bool,
}

/// Pure control-state to button table.
pub fn control_buttons(control: Control) -> ControlButtons {
    match control {
        Control::Agent => ControlButtons {
            pause_resume: Some(("❚❚ Pause", ControlCmd::Pause)),
            takeover_handback: Some(("Take over", ControlCmd::TakeOver)),
            stop: true,
            restart: false,
        },
        Control::Paused => ControlButtons {
            pause_resume: Some(("▶ Resume", ControlCmd::Resume)),
            takeover_handback: Some(("Take over", ControlCmd::TakeOver)),
            stop: true,
            restart: false,
        },
        Control::User => ControlButtons {
            pause_resume: None,
            takeover_handback: Some(("Hand back", ControlCmd::HandBack)),
            stop: true,
            restart: false,
        },
        Control::Stopped => ControlButtons {
            pause_resume: None,
            takeover_handback: None,
            stop: false,
            restart: true,
        },
    }
}

/// Canvas control-state copy.
pub fn control_label(control: Control) -> &'static str {
    match control {
        Control::Agent => "Agent is driving",
        Control::Paused => "Paused",
        Control::User => "You are driving",
        Control::Stopped => "Stopped",
    }
}

/// Input is forwarded only after Take over puts the tab in user control.
pub fn may_forward_input(control: Control) -> bool {
    control == Control::User
}

fn button(ui: &mut Ui, theme: &Theme, label: &str, primary: bool, danger: bool) -> egui::Response {
    let c = theme.colors;
    let (fill, stroke, text) = if primary {
        (c.primary_bg, c.primary_bg, c.primary_text)
    } else {
        (
            c.surface_2,
            c.border_strong,
            if danger { c.error } else { c.text },
        )
    };
    ui.add(
        egui::Button::new(
            RichText::new(label)
                .font(font_medium(theme.text.small))
                .color(text),
        )
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(theme.radii.r7))
        .min_size(vec2(0.0, theme.sizes.button)),
    )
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

/// Draw the toolbar row.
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
    ui.add_space(theme.space.s14);

    if tab.control == Control::Agent {
        let font = font_semibold(theme.text.micro);
        let galley = ui
            .painter()
            .layout_no_wrap("● LIVE".to_owned(), font, c.live_text);
        let height = theme.sizes.browser_badge;
        let rect = egui::Rect::from_min_size(
            egui::pos2(ui.cursor().left(), ui.max_rect().center().y - height / 2.0),
            vec2(galley.size().x + theme.space.s8 * 2.0, height),
        );
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme.radii.r6), c.live_bg);
        ui.painter().galley(
            egui::pos2(
                rect.center().x - galley.size().x / 2.0,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            c.live_text,
        );
        ui.allocate_rect(rect, Sense::hover());
        ui.add_space(theme.space.s8);
    }

    let editable = pane.segment == BrowserTabSegment::User || tab.control == Control::User;
    let address_width = (ui.available_width() - theme.sizes.right_panel - theme.sizes.sidebar)
        .max(theme.sizes.explorer);
    let address_rect = egui::Rect::from_min_size(
        ui.cursor().min,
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
        if pane.address_tab != Some(tab.id) {
            pane.address_tab = Some(tab.id);
            pane.address_draft = tab.url.clone();
        }
        let text_rect = address_rect.shrink2(vec2(theme.space.s12, 0.0));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(text_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let edit = egui::TextEdit::singleline(&mut pane.address_draft)
            .desired_width(text_rect.width())
            .frame(egui::Frame::NONE)
            .font(egui::TextStyle::Monospace)
            .text_color(c.text_2);
        let response = child.add(edit);
        if response.lost_focus() && child.input(|input| input.key_pressed(egui::Key::Enter)) {
            match HttpUrl::new(pane.address_draft.trim()) {
                Ok(url) => {
                    pane.blocked_notice = None;
                    out.actions
                        .push(BrowserAction::Navigate { tab: tab.id, url });
                }
                Err(_) => {
                    pane.blocked_notice = Some(
                        "That address is blocked. Browser tabs allow only http:// and https://."
                            .to_owned(),
                    );
                }
            }
        }
    } else {
        let font = egui::FontId::monospace(theme.text.dense);
        let galley = ui.painter().layout_no_wrap(tab.url.clone(), font, c.text_2);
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
    ui.add_space(theme.space.s10);
    ui.label(
        RichText::new(control_label(tab.control))
            .font(font_regular(theme.text.dense))
            .color(c.text_muted),
    );
    ui.add_space(theme.space.s10);

    let buttons = control_buttons(tab.control);
    if let Some((label, cmd)) = buttons.pause_resume
        && button(ui, theme, label, false, false).clicked()
    {
        out.actions
            .push(BrowserAction::Control { tab: tab.id, cmd });
    }
    if let Some((label, cmd)) = buttons.takeover_handback {
        ui.add_space(theme.space.s6);
        if button(ui, theme, label, true, false).clicked() {
            out.actions
                .push(BrowserAction::Control { tab: tab.id, cmd });
        }
    }
    if buttons.stop {
        ui.add_space(theme.space.s6);
        if button(ui, theme, "Stop", false, true).clicked() {
            out.actions.push(BrowserAction::Control {
                tab: tab.id,
                cmd: ControlCmd::Stop,
            });
        }
    }
    if buttons.restart {
        ui.add_space(theme.space.s6);
        if button(ui, theme, "Resume", true, false).clicked() {
            out.actions.push(BrowserAction::Control {
                tab: tab.id,
                cmd: ControlCmd::Restart,
            });
        }
    }
}
