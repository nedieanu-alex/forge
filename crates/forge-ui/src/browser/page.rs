//! Page surface: letterboxed frames, banners and user-input forwarding.

use egui::{
    ColorImage, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, TextureOptions, Ui, vec2,
};
use forge_core::browser::{BrowserInput, Control, DevicePreset, KeyMods, MouseButton};
use forge_core::ipc_browser::ViewportHint;

use super::{BrowserAction, BrowserOutput, BrowserPane, may_forward_input};
use crate::theme::{Theme, font_regular};

/// Fit a device viewport into a UI rectangle without distortion, centred both ways.
pub fn letterbox(area: Rect, width: u32, height: u32) -> Rect {
    if width == 0 || height == 0 || area.width() <= 0.0 || area.height() <= 0.0 {
        return Rect::NOTHING;
    }
    let aspect = width as f32 / height as f32;
    let mut size = vec2(area.width(), area.width() / aspect);
    if size.y > area.height() {
        size = vec2(area.height() * aspect, area.height());
    }
    Rect::from_center_size(area.center(), size)
}

pub fn device_letterbox(area: Rect, preset: DevicePreset) -> Rect {
    let spec = preset.spec();
    letterbox(area, spec.width, spec.height)
}

/// Map a pointer position inside the letterboxed texture rectangle to page CSS pixels.
pub fn map_to_page(rect: Rect, viewport: ViewportHint, pos: Pos2) -> Option<(i32, i32)> {
    if !rect.contains(pos) || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return None;
    }
    let nx = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    let ny = ((pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
    let x = (nx * viewport.width as f32).round() as i32;
    let y = (ny * viewport.height as f32).round() as i32;
    Some((x.min(viewport.width as i32), y.min(viewport.height as i32)))
}

/// Debounced viewport hints for panel resizes.
#[derive(Default)]
pub struct ViewportHintDebouncer {
    sent: Option<ViewportHint>,
    pending: Option<(ViewportHint, u64)>,
}

impl ViewportHintDebouncer {
    /// Offer a new hint. The first goes out immediately; later sizes wait 120 ms stable.
    pub fn offer(&mut self, hint: ViewportHint, now_ms: u64) -> Option<ViewportHint> {
        if self.sent == Some(hint) {
            return None;
        }
        if self.sent.is_none() {
            self.sent = Some(hint);
            return Some(hint);
        }
        match self.pending {
            Some((pending, since)) if pending == hint => {
                if now_ms.saturating_sub(since) >= 120 {
                    self.sent = Some(hint);
                    self.pending = None;
                    Some(hint)
                } else {
                    None
                }
            }
            _ => {
                self.pending = Some((hint, now_ms));
                None
            }
        }
    }
}

/// Physical-pixel hint for a page rectangle.
pub fn viewport_hint(rect: Rect, pixels_per_point: f32) -> ViewportHint {
    ViewportHint {
        width: (rect.width() * pixels_per_point).round().max(1.0) as u32,
        height: (rect.height() * pixels_per_point).round().max(1.0) as u32,
    }
}

fn banner<'a>(
    control: Control,
    crashed: Option<&'a str>,
    blocked: Option<&'a str>,
) -> Option<(String, BannerKind)> {
    if let Some(text) = blocked {
        return Some((text.to_owned(), BannerKind::Blocked));
    }
    if let Some(message) = crashed {
        return Some((
            format!("Browser crashed and will restart once: {message}"),
            BannerKind::Crashed,
        ));
    }
    match control {
        Control::Paused => Some((
            "Paused — the agent waits before its next browser step.".to_owned(),
            BannerKind::Paused,
        )),
        Control::User => Some((
            "You are driving. Input goes to the page; the agent waits.".to_owned(),
            BannerKind::User,
        )),
        Control::Stopped => Some((
            "Stopped — browser use is revoked for this session.".to_owned(),
            BannerKind::Stopped,
        )),
        Control::Agent => None,
    }
}

#[derive(Clone, Copy)]
enum BannerKind {
    Paused,
    User,
    Stopped,
    Crashed,
    Blocked,
}

fn dom_key(key: egui::Key) -> (String, String) {
    let debug = format!("{key:?}");
    if debug.len() == 1 && debug.as_bytes()[0].is_ascii_uppercase() {
        return (debug.to_lowercase(), format!("Key{debug}"));
    }
    if debug.len() == 1 && debug.as_bytes()[0].is_ascii_digit() {
        return (debug.clone(), format!("Digit{debug}"));
    }
    let key_name = match key {
        egui::Key::Space => " ".to_owned(),
        egui::Key::Colon => ":".to_owned(),
        egui::Key::Comma => ",".to_owned(),
        egui::Key::Backslash => "\\".to_owned(),
        egui::Key::Slash => "/".to_owned(),
        egui::Key::Pipe => "|".to_owned(),
        egui::Key::Questionmark => "?".to_owned(),
        egui::Key::Exclamationmark => "!".to_owned(),
        egui::Key::OpenBracket => "[".to_owned(),
        egui::Key::CloseBracket => "]".to_owned(),
        egui::Key::OpenCurlyBracket => "{".to_owned(),
        egui::Key::CloseCurlyBracket => "}".to_owned(),
        egui::Key::Backtick => "`".to_owned(),
        egui::Key::Minus => "-".to_owned(),
        egui::Key::Period => ".".to_owned(),
        egui::Key::Plus => "+".to_owned(),
        egui::Key::Equals => "=".to_owned(),
        egui::Key::Semicolon => ";".to_owned(),
        egui::Key::Quote => "'".to_owned(),
        _ => debug.clone(),
    };
    (key_name, debug)
}

fn mouse_button(button: egui::PointerButton) -> Option<MouseButton> {
    match button {
        egui::PointerButton::Primary => Some(MouseButton::Left),
        egui::PointerButton::Secondary => Some(MouseButton::Right),
        egui::PointerButton::Middle => Some(MouseButton::Middle),
        egui::PointerButton::Extra1 | egui::PointerButton::Extra2 => None,
    }
}

fn key_mods(mods: egui::Modifiers) -> KeyMods {
    KeyMods {
        alt: mods.alt,
        ctrl: mods.ctrl,
        meta: mods.mac_cmd,
        shift: mods.shift,
    }
}

/// Draw the page area and collect input actions.
pub fn show_page(ui: &mut Ui, theme: &Theme, pane: &mut BrowserPane, out: &mut BrowserOutput) {
    let c = theme.colors;
    let Some(tab) = pane.selected_tab() else {
        if let Some(old_tab) = pane.subscribed_tab.take() {
            out.actions
                .push(BrowserAction::Unsubscribe { tab: old_tab });
        }
        let notice = pane.blocked_notice.clone();
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("No browser tab")
                        .font(font_regular(theme.text.page_title))
                        .color(c.text_muted),
                );
                // A failed `+` explains itself here; there is no tab to carry a banner.
                if let Some(notice) = notice {
                    ui.add_space(theme.space.s8);
                    ui.label(
                        RichText::new(notice)
                            .font(font_regular(theme.text.base))
                            .color(c.error),
                    );
                }
            });
        });
        return;
    };
    let area = ui.max_rect().shrink(theme.space.s18);
    let mut top = area.top();
    let crashed = match &pane.view.phase {
        forge_core::browser::BrowserPhase::Crashed { message } => Some(message.as_str()),
        _ => None,
    };
    if let Some((text, kind)) = banner(tab.control, crashed, pane.blocked_notice.as_deref()) {
        let height = theme.sizes.button + theme.space.s8;
        let rect = Rect::from_min_size(egui::pos2(area.left(), top), vec2(area.width(), height));
        let color = match kind {
            BannerKind::Paused => c.warn,
            BannerKind::User => c.border_focus,
            BannerKind::Stopped | BannerKind::Crashed | BannerKind::Blocked => c.error,
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(theme.radii.r8),
            c.surface,
            Stroke::new(1.0, color),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            text,
            font_regular(theme.text.dense),
            c.text_2,
        );
        top += height + theme.space.s8;
    }

    let page_area = Rect::from_min_max(egui::pos2(area.left(), top), area.max);
    let frame_rect = device_letterbox(page_area, tab.device);
    if frame_rect == Rect::NOTHING {
        return;
    }
    ui.painter()
        .rect_filled(frame_rect, CornerRadius::same(theme.radii.r12), c.bone);

    if let Some(frame) = pane.frames.get(tab.id) {
        let image: ColorImage = frame.image.clone();
        let texture = pane.textures.entry(tab.id).or_insert_with(|| {
            ui.ctx().load_texture(
                format!("browser-tab-{}", tab.id.0),
                image.clone(),
                TextureOptions::LINEAR,
            )
        });
        texture.set(image, TextureOptions::LINEAR);
        ui.painter().image(
            texture.id(),
            frame_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            c.text_strong,
        );
    } else {
        ui.painter().text(
            frame_rect.center(),
            egui::Align2::CENTER_CENTER,
            "Waiting for the first frame",
            font_regular(theme.text.dense),
            c.text_muted,
        );
    }

    let ppp = ui.ctx().pixels_per_point();
    let hint = viewport_hint(frame_rect, ppp);
    let now_ms = (ui.input(|input| input.time) * 1_000.0).max(0.0) as u64;
    if pane.subscribed_tab != Some(tab.id) {
        if let Some(old_tab) = pane.subscribed_tab {
            out.actions
                .push(BrowserAction::Unsubscribe { tab: old_tab });
        }
        pane.subscribed_tab = Some(tab.id);
        pane.viewport_hints = ViewportHintDebouncer::default();
    }
    if let Some(hint) = pane.viewport_hints.offer(hint, now_ms) {
        out.actions
            .push(BrowserAction::Subscribe { tab: tab.id, hint });
    }

    let response = ui.interact(
        frame_rect,
        ui.scope_id().with(("browser_page", tab.id)),
        Sense::click_and_drag(),
    );
    if response.clicked() {
        response.request_focus();
    }
    if !may_forward_input(tab.control) {
        return;
    }
    let spec = tab.device.spec();
    let page_viewport = ViewportHint {
        width: spec.width,
        height: spec.height,
    };
    let events = ui.input(|input| input.events.clone());
    let latest_move = ui.input(|input| input.pointer.hover_pos());
    let mut move_input = None;
    if let Some(pos) = latest_move
        && let Some((x, y)) = map_to_page(frame_rect, page_viewport, pos)
        && response.hovered()
    {
        move_input = pane.coalescer.push(x, y, now_ms);
    }
    if move_input.is_none() && response.hovered() {
        move_input = pane.coalescer.tick(now_ms);
    }
    if let Some(input) = move_input {
        out.actions
            .push(BrowserAction::Input { tab: tab.id, input });
    }
    for event in events {
        match event {
            egui::Event::PointerButton {
                pos,
                button,
                pressed,
                ..
            } if frame_rect.contains(pos) => {
                if pressed {
                    response.request_focus();
                }
                if let Some(button) = mouse_button(button)
                    && let Some((x, y)) = map_to_page(frame_rect, page_viewport, pos)
                {
                    let input = if pressed {
                        BrowserInput::Down {
                            x,
                            y,
                            button,
                            clicks: 1,
                        }
                    } else {
                        BrowserInput::Up { x, y, button }
                    };
                    out.actions
                        .push(BrowserAction::Input { tab: tab.id, input });
                }
            }
            egui::Event::Text(text) if response.has_focus() => {
                out.actions.push(BrowserAction::Input {
                    tab: tab.id,
                    input: BrowserInput::Text { text },
                });
            }
            egui::Event::Key {
                key,
                pressed,
                modifiers,
                ..
            } if response.has_focus() => {
                let (dom_key_name, dom_code) = dom_key(key);
                out.actions.push(BrowserAction::Input {
                    tab: tab.id,
                    input: BrowserInput::Key {
                        down: pressed,
                        key: dom_key_name,
                        code: dom_code,
                        mods: key_mods(modifiers),
                        text: None,
                    },
                });
            }
            _ => {}
        }
    }
    if response.hovered() {
        let delta = ui.input(|input| input.smooth_scroll_delta);
        if delta != vec2(0.0, 0.0)
            && let Some(pos) = ui.input(|input| input.pointer.hover_pos())
            && let Some((x, y)) = map_to_page(frame_rect, page_viewport, pos)
        {
            out.actions.push(BrowserAction::Input {
                tab: tab.id,
                input: BrowserInput::Wheel {
                    x,
                    y,
                    dx: delta.x.round() as i32,
                    dy: delta.y.round() as i32,
                },
            });
        }
    }
}
