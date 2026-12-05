//! The composer: status slot, text area, attachment chips, engine/model/effort pickers,
//! mode switch, context ring and the Send ↔ Stop button.

pub mod agent_picker;
pub mod pair;

use std::path::PathBuf;

use egui::{
    Color32, CornerRadius, Frame, Key, Margin, Pos2, RichText, Sense, Stroke, StrokeKind, Ui, vec2,
};

use forge_core::acp::{AgentId, ConfigOption, UserAgent};
use forge_core::agent::{AgentMode, SessionRow, SessionSettings};
use forge_core::ipc::EngineInfo;
use forge_core::ui_drive::UiRegion;

use crate::agent::state::{
    AgentLists, SessionUi, StatusSlot, context_window_tokens, hydra_status_text, status_slot,
};
use crate::drive::{AgentControl, agent_region};
use crate::heads::model::HeadsModel;
use crate::sessions::{SessionMenuOutput, session_menu_contents};
use crate::theme::{Theme, font_medium, font_regular, font_semibold};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentRequest {
    ReadOptions(AgentId),
    Add(UserAgent),
    Remove(AgentId),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposerOutput {
    pub send: bool,
    pub stop: bool,
    /// Interrupt the lead turn and every running head.
    pub stop_all: bool,
    /// The mode/engine/model/effort selection changed: persist the settings.
    pub settings_changed: bool,
    /// The user picked new settings (valid with `settings_changed`).
    pub settings: Option<SessionSettings>,
    /// The user asked to attach a file (shell opens the picker).
    pub attach_file: bool,
    pub remove_attachment: Option<PathBuf>,
    /// Session-menu actions from the composer overflow button.
    pub menu: SessionMenuOutput,
    /// The user flipped the picker's "Update model lists" switch.
    pub model_updates: Option<bool>,
    pub agent_requests: Vec<AgentRequest>,
}

/// What Enter does inside the composer's text area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnterAction {
    Send,
    Newline,
}

/// Enter sends; Shift+Enter inserts a newline.
pub fn enter_action(shift: bool) -> EnterAction {
    if shift {
        EnterAction::Newline
    } else {
        EnterAction::Send
    }
}

/// While the session runs, the Send button becomes Stop.
pub fn send_button_is_stop(ui: &SessionUi) -> bool {
    ui.running_turn.is_some()
}

/// The engine/model chip label, single-engine style per §6.9.
pub fn engine_chip_label(settings: &SessionSettings, engines: &[EngineInfo]) -> String {
    let engine = agent_picker::agent_short_name(engines, settings.engine, settings.agent());
    match &settings.model {
        Some(model) => format!("{} · {}", engine, model.as_str()),
        None => engine.to_owned(),
    }
}

fn chip(
    ui: &mut Ui,
    theme: &Theme,
    label: &str,
    enabled: bool,
    dot: Option<Color32>,
    max_width: f32,
) -> egui::Response {
    let c = theme.colors;
    let colour = if enabled { c.text_2 } else { c.text_disabled };
    let dot_w = dot.map_or(0.0, |_| theme.sizes.chip_dot_small + 4.0);
    let mut job = egui::text::LayoutJob::simple_singleline(
        label.to_owned(),
        font_regular(theme.text.chip),
        colour,
    );
    if max_width.is_finite() {
        job.wrap = egui::text::TextWrapping::truncate_at_width((max_width - dot_w - 14.0).max(0.0));
    }
    let galley = ui.painter().layout_job(job);
    let width = galley.size().x + dot_w + 14.0;
    let height = theme.sizes.small_btn;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let fill = if response.hovered() && enabled {
        c.hover
    } else {
        c.surface
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(theme.radii.r7),
        fill,
        Stroke::new(1.0, c.border),
        StrokeKind::Inside,
    );
    let mut x = rect.left() + 7.0;
    if let Some(dot) = dot {
        ui.painter().circle_filled(
            Pos2::new(x + theme.sizes.chip_dot_small / 2.0, rect.center().y),
            theme.sizes.chip_dot_small / 2.0,
            dot,
        );
        x += theme.sizes.chip_dot_small + 4.0;
    }
    let elided = galley.elided;
    ui.painter().galley(
        Pos2::new(x, rect.center().y - galley.size().y / 2.0),
        galley,
        colour,
    );
    if elided {
        response.on_hover_text(label)
    } else {
        response
    }
}

/// Responsive footer plan for the composer. The IDE right panel is narrower than the
/// agentic composer's canvas width, so secondary chips collapse before they overlap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComposerFooterLayout {
    /// Use compact chip and segmented-control labels/padding.
    pub compact: bool,
    pub show_agent: bool,
}

/// Width breakpoint in points. Below it the footer drops the Agent chip and compacts the rest.
pub fn composer_footer_layout(width: f32) -> ComposerFooterLayout {
    let compact = width < 460.0;
    ComposerFooterLayout {
        compact,
        show_agent: !compact,
    }
}

struct ModeEntry {
    label: String,
    hover: Option<String>,
    active: bool,
}

struct Modes {
    agent: Option<ConfigOption>,
    entries: Vec<ModeEntry>,
}

const FORGE_MODES: [(AgentMode, &str); 3] = [
    (AgentMode::Build, "Build"),
    (AgentMode::Plan, "Plan"),
    (AgentMode::Ask, "Ask"),
];

fn mode_entries(engines: &[EngineInfo], settings: &SessionSettings) -> Modes {
    let agent = settings
        .pair
        .is_none()
        .then(|| agent_picker::mode_option(agent_picker::session_engine(engines, settings)))
        .flatten()
        .cloned();
    let entries = match &agent {
        Some(option) => {
            let active =
                agent_picker::active_mode(option, settings).map(|value| value.value.clone());
            option
                .values
                .iter()
                .map(|value| ModeEntry {
                    label: agent_picker::mode_label(&value.name).to_owned(),
                    hover: Some(
                        value
                            .description
                            .clone()
                            .unwrap_or_else(|| value.name.clone()),
                    ),
                    active: active.as_deref() == Some(value.value.as_str()),
                })
                .collect()
        }
        None => FORGE_MODES
            .iter()
            .map(|(mode, label)| ModeEntry {
                label: (*label).to_owned(),
                hover: None,
                active: settings.mode == *mode,
            })
            .collect(),
    };
    Modes { agent, entries }
}

fn mode_agent_id(label: &str, index: usize) -> String {
    let slug: String = label
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if slug.is_empty() {
        format!("composer.mode.item{index}")
    } else {
        format!("composer.mode.{slug}")
    }
}

const NO_ENGINE_REASON: &str = "no agent engine is installed";

fn pick_mode(
    modes: &Modes,
    index: usize,
    settings: &mut SessionSettings,
    output: &mut ComposerOutput,
) {
    match &modes.agent {
        Some(option) => {
            if let Some(value) = option.values.get(index) {
                agent_picker::pick_agent_mode(settings, option, value);
                output.settings_changed = true;
            }
        }
        None => {
            if let Some((mode, _)) = FORGE_MODES.get(index) {
                settings.mode = *mode;
                output.settings_changed = true;
            }
        }
    }
}

fn segment_min_width(compact: bool) -> f32 {
    if compact { 30.0 } else { 40.0 }
}

fn segment_width(ui: &Ui, theme: &Theme, modes: &Modes, compact: bool) -> f32 {
    let padding = ui.spacing().button_padding.x;
    let buttons: f32 = modes
        .entries
        .iter()
        .map(|entry| {
            let text = ui.painter().layout_no_wrap(
                entry.label.clone(),
                font_medium(theme.text.chip),
                theme.colors.text_strong,
            );
            (text.size().x + 2.0 * padding).max(segment_min_width(compact))
        })
        .sum();
    let gaps = 2.0 * modes.entries.len().saturating_sub(1) as f32;
    buttons + gaps + 6.0
}

fn mode_menu_label(modes: &Modes) -> String {
    let active = modes
        .entries
        .iter()
        .find(|entry| entry.active)
        .or_else(|| modes.entries.first())
        .map_or("Mode", |entry| entry.label.as_str());
    format!("{active} ⌄")
}

fn mode_menu(
    ui: &mut Ui,
    theme: &Theme,
    modes: &Modes,
    settings: &mut SessionSettings,
    output: &mut ComposerOutput,
) {
    let c = theme.colors;
    let button = chip(
        ui,
        theme,
        &mode_menu_label(modes),
        true,
        None,
        f32::INFINITY,
    );
    AgentControl::button("composer.mode", mode_menu_label(modes)).attach(ui, &button);
    egui::Popup::menu(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .gap(theme.space.s4)
        .frame(crate::sessions::popup_frame(theme))
        .show(|ui| {
            for (index, entry) in modes.entries.iter().enumerate() {
                let text = RichText::new(&entry.label)
                    .font(if entry.active {
                        font_medium(theme.text.dense)
                    } else {
                        font_regular(theme.text.dense)
                    })
                    .color(if entry.active {
                        c.text_strong
                    } else {
                        c.text_2
                    });
                let item = ui.add(
                    egui::Button::new(text)
                        .fill(if entry.active {
                            c.border_strong
                        } else {
                            Color32::TRANSPARENT
                        })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(theme.radii.r6)),
                );
                let item = match &entry.hover {
                    Some(hover) => item.on_hover_text(hover),
                    None => item,
                };
                AgentControl::menu_item(mode_agent_id(&entry.label, index), entry.label.as_str())
                    .selected(entry.active)
                    .protected()
                    .attach(ui, &item);
                if item.clicked() {
                    if !entry.active {
                        pick_mode(modes, index, settings, output);
                    }
                    egui::Popup::close_all(ui.ctx());
                }
            }
        });
}

fn right_group_width(ui: &Ui, theme: &Theme) -> f32 {
    let dots = ui.painter().layout_no_wrap(
        "⋯".to_owned(),
        egui::TextStyle::Button.resolve(ui.style()),
        theme.colors.text_muted,
    );
    let gap = ui.spacing().item_spacing.x;
    theme.sizes.send_btn
        + gap
        + dots.size().x
        + 2.0 * ui.spacing().button_padding.x
        + gap
        + theme.sizes.ring
}

fn mode_segment(
    ui: &mut Ui,
    theme: &Theme,
    modes: &Modes,
    settings: &mut SessionSettings,
    output: &mut ComposerOutput,
    compact: bool,
) {
    let c = theme.colors;
    let segment_button = |ui: &mut Ui, label: &str, active: bool| {
        let text = RichText::new(label)
            .font(if active {
                font_medium(theme.text.chip)
            } else {
                font_regular(theme.text.chip)
            })
            .color(if active { c.text_strong } else { c.text_muted });
        let button = egui::Button::new(text)
            .fill(if active {
                c.border_strong
            } else {
                Color32::TRANSPARENT
            })
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(theme.radii.r6))
            .min_size(vec2(
                segment_min_width(compact),
                theme.sizes.small_btn - 4.0,
            ));
        ui.add(button)
    };
    Frame::new()
        .fill(c.seg_bg)
        .stroke(Stroke::new(1.0, c.border_strong))
        .corner_radius(CornerRadius::same(theme.radii.r8))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (index, entry) in modes.entries.iter().enumerate() {
                let button = segment_button(ui, &entry.label, entry.active);
                let button = match &entry.hover {
                    Some(hover) => button.on_hover_text(hover),
                    None => button,
                };
                AgentControl::tab(mode_agent_id(&entry.label, index), entry.label.as_str())
                    .selected(entry.active)
                    .protected()
                    .attach(ui, &button);
                if button.clicked() && !entry.active {
                    pick_mode(modes, index, settings, output);
                }
            }
        });
}

fn status_slot_row(ui: &mut Ui, theme: &Theme, slot: &StatusSlot, output: &mut ComposerOutput) {
    let c = theme.colors;
    let (dot, text, colour) = match slot {
        StatusSlot::PlanWaiting => (
            c.warn,
            "Plan ready — approve it in the transcript".to_owned(),
            c.text_2,
        ),
        StatusSlot::Running {
            seconds,
            tool_calls,
        } => (
            c.ok,
            format!("Working · {seconds} s · {tool_calls} tool calls"),
            c.text_2,
        ),
        StatusSlot::Hydra { text } => (c.ok, text.clone(), c.text_2),
        StatusSlot::Error(message) => (c.error, message.clone(), c.error),
    };
    let width = ui.available_width();
    let height = 30.0;
    let rect = egui::Rect::from_min_size(ui.cursor().min, vec2(width, height));
    ui.painter().rect(
        rect,
        CornerRadius::same(theme.radii.r8),
        c.panel,
        Stroke::new(1.0, c.border),
        StrokeKind::Inside,
    );
    ui.painter().circle_filled(
        rect.left_center() + vec2(12.0, 0.0),
        theme.sizes.chip_dot_small / 2.0,
        dot,
    );
    let hydra = matches!(slot, StatusSlot::Hydra { .. });
    let button_rect =
        egui::Rect::from_center_size(rect.right_center() - vec2(48.0, 0.0), vec2(72.0, 22.0));
    let text_left = rect.left() + 22.0;
    let text_right = if hydra {
        button_rect.left() - theme.space.s8
    } else {
        rect.right() - theme.space.s12
    };
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.replace('\n', " "),
        font_regular(theme.text.small),
        colour,
    );
    job.wrap = egui::text::TextWrapping {
        max_width: (text_right - text_left).max(0.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = ui.painter().layout_job(job);
    let elided = galley.elided;
    ui.painter().galley(
        egui::pos2(text_left, rect.center().y - galley.size().y / 2.0),
        galley,
        colour,
    );
    if hydra {
        let response = ui.interact(
            button_rect,
            ui.scope_id().with("hydra-stop-all"),
            Sense::click(),
        );
        AgentControl::button("composer.stop_all", "Stop all").attach(ui, &response);
        ui.painter().rect(
            button_rect,
            CornerRadius::same(theme.radii.r6),
            c.surface_2,
            Stroke::new(1.0, c.border_strong),
            StrokeKind::Inside,
        );
        ui.painter().text(
            button_rect.center(),
            egui::Align2::CENTER_CENTER,
            "Stop all",
            font_regular(theme.text.meta),
            c.text,
        );
        if response.clicked() {
            output.stop_all = true;
        }
    }
    let response = ui.allocate_rect(rect, Sense::hover());
    if elided {
        response.on_hover_text(text);
    }
    ui.add_space(6.0);
}

fn context_ring(ui: &mut Ui, theme: &Theme, session_ui: &SessionUi, settings: &SessionSettings) {
    let c = theme.colors;
    let size = theme.sizes.ring;
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let centre = rect.center();
    let spec = settings.effective_engine_spec();
    let window = context_window_tokens(spec.engine, spec.model.as_ref().map(|m| m.as_str()));
    let used = session_ui.input_tokens + session_ui.output_tokens;
    ui.painter()
        .circle_stroke(centre, size / 2.0 - 1.5, Stroke::new(2.0, c.border));
    if let Some(window) = window {
        let fraction = (used as f32 / window as f32).clamp(0.0, 1.0);
        if fraction > 0.005 {
            let angle = fraction * std::f32::consts::TAU;
            let points = (8.0 + 64.0 * fraction) as usize;
            let mut pts = Vec::with_capacity(points + 1);
            for i in 0..=points {
                let a = -std::f32::consts::FRAC_PI_2 + angle * (i as f32 / points as f32);
                pts.push(centre + vec2(a.cos(), a.sin()) * (size / 2.0 - 1.5));
            }
            ui.painter().add(egui::Shape::line(
                pts,
                Stroke::new(2.0, if fraction > 0.9 { c.warn } else { c.text_muted }),
            ));
        }
    }
}

/// The plus menu: Attach file…, Mention file, Set goal….
fn plus_menu(
    button: &egui::Response,
    theme: &Theme,
    output: &mut ComposerOutput,
    ui_insert: &mut bool,
) {
    let c = theme.colors;
    let frame = Frame::new()
        .fill(c.surface_2)
        .stroke(Stroke::new(1.0, c.border_strong))
        .corner_radius(CornerRadius::same(theme.radii.r10))
        .inner_margin(Margin::same(theme.space.s6 as i8));
    egui::Popup::menu(button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .gap(theme.space.s4)
        .frame(frame)
        .width(180.0)
        .show(|ui| {
            let attach = ui.add(
                egui::Button::new(
                    RichText::new("Attach file…")
                        .size(theme.text.dense)
                        .color(c.text_2),
                )
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE),
            );
            AgentControl::menu_item("composer.plus.attach", "Attach file…").attach(ui, &attach);
            if attach.clicked() {
                output.attach_file = true;
                egui::Popup::close_all(ui.ctx());
            }
            let mention = ui.add(
                egui::Button::new(
                    RichText::new("Mention file")
                        .size(theme.text.dense)
                        .color(c.text_2),
                )
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE),
            );
            AgentControl::menu_item("composer.plus.mention", "Mention file").attach(ui, &mention);
            if mention.clicked() {
                *ui_insert = true;
                egui::Popup::close_all(ui.ctx());
            }
            let goal = ui.add_enabled(
                false,
                egui::Button::new(
                    RichText::new("Set goal… — Planner, M8")
                        .size(theme.text.dense)
                        .color(c.text_disabled),
                )
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE),
            );
            AgentControl::menu_item("composer.goal", "Set goal…")
                .disabled("arrives in M8")
                .attach(ui, &goal);
        });
}

/// Draw the composer for the selected session. `engines` feeds the pickers; `installed`
/// false means no engine is usable and the box renders disabled.
#[allow(clippy::too_many_arguments)]
pub fn show_composer(
    ui: &mut Ui,
    theme: &Theme,
    row: &SessionRow,
    session_ui: &mut SessionUi,
    engines: &[EngineInfo],
    model_updates: bool,
    lists: &AgentLists,
    any_installed: bool,
    focus: bool,
    heads: Option<&HeadsModel>,
) -> ComposerOutput {
    let c = theme.colors;
    let mut output = ComposerOutput::default();
    agent_region(ui, UiRegion::Composer);
    let mut settings = row.settings.clone();
    let width = theme
        .sizes
        .composer_max_width
        .min(ui.available_width())
        .max(240.0);
    let footer = composer_footer_layout(width);

    ui.vertical_centered(|ui| {
        ui.set_width(width);
        let now = forge_core::now_ms().max(0) as u64;
        let hydra = heads.and_then(|model| {
            hydra_status_text(session_ui.running_turn.is_some(), model)
                .map(|text| StatusSlot::Hydra { text })
        });
        let slot = hydra.or_else(|| status_slot(session_ui, now));
        if let Some(slot) = slot {
            status_slot_row(ui, theme, &slot, &mut output);
        }
        Frame::new()
            .fill(c.surface)
            .stroke(Stroke::new(1.0, c.border_focus))
            .corner_radius(CornerRadius::same(theme.radii.r12))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(width - 22.0);
                if !session_ui.attachments.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        let mut remove = None;
                        for (index, path) in session_ui.attachments.iter().enumerate() {
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            let label = format!("{name} ×");
                            let attachment = chip(ui, theme, &label, true, None, f32::INFINITY);
                            AgentControl::button(
                                format!("composer.attachment.remove:{index}"),
                                label.as_str(),
                            )
                            .attach(ui, &attachment);
                            if attachment.clicked() {
                                remove = Some(path.clone());
                            }
                        }
                        if let Some(path) = remove {
                            output.remove_attachment = Some(path);
                        }
                    });
                    ui.add_space(4.0);
                }
                // Text area: Enter sends, Shift+Enter newlines.
                let text_edit = egui::TextEdit::multiline(&mut session_ui.draft)
                    .desired_rows(2)
                    .hint_text(RichText::new("Describe the change… @ file").color(c.text_disabled))
                    .frame(egui::Frame::NONE)
                    .font(font_regular(theme.text.base))
                    .desired_width(f32::INFINITY);
                let response = ui.add_enabled(any_installed, text_edit);
                AgentControl::text_input("composer.input", "Describe the change… @ file")
                    .enabled(any_installed, NO_ENGINE_REASON)
                    .attach(ui, &response);
                if focus {
                    response.request_focus();
                }
                let composer_focused = response.has_focus();
                let enter = composer_focused && ui.input(|i| i.key_pressed(Key::Enter));
                let shift = ui.input(|i| i.modifiers.shift);
                if enter
                    && enter_action(shift) == EnterAction::Send
                    && !session_ui.sending
                    && !session_ui.draft.trim().is_empty()
                {
                    output.send = true;
                    // Swallow the key so no newline is inserted.
                    ui.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, Key::Enter);
                    });
                }
                ui.add_space(6.0);
                // Bottom row: + · agent chip · Agent · mode · ring · ⋯ · send.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let gap = ui.spacing().item_spacing.x;
                    let right_width = right_group_width(ui, theme);
                    let plus = chip(ui, theme, "+", any_installed, None, f32::INFINITY);
                    AgentControl::button("composer.plus", "Add to message")
                        .enabled(any_installed, NO_ENGINE_REASON)
                        .attach(ui, &plus);
                    let mut insert_at = false;
                    plus_menu(&plus, theme, &mut output, &mut insert_at);
                    if insert_at {
                        session_ui.draft.push('@');
                        response.request_focus();
                    }

                    // One agent chip: engine, model and effort, or a Hydra pair (D135).
                    let agent_label =
                        agent_picker::agent_chip_label(&settings, engines, footer.compact);
                    let dot = agent_picker::agent_chip_dot(&c, &settings);
                    let modes = mode_entries(engines, &settings);
                    let menu_width = ui
                        .painter()
                        .layout_no_wrap(
                            mode_menu_label(&modes),
                            font_regular(theme.text.chip),
                            c.text_2,
                        )
                        .size()
                        .x
                        + 14.0;
                    let agent_room = ui.available_width() - menu_width - right_width - 3.0 * gap;
                    let agent_button = chip(
                        ui,
                        theme,
                        &agent_label,
                        any_installed,
                        Some(dot),
                        agent_room.max(theme.sizes.small_btn),
                    );
                    AgentControl::button("composer.agent", agent_label.as_str())
                        .enabled(any_installed, NO_ENGINE_REASON)
                        .attach(ui, &agent_button);
                    if any_installed {
                        agent_picker::agent_picker(
                            &agent_button,
                            theme,
                            agent_picker::PickerData {
                                engines,
                                model_updates,
                                lists,
                            },
                            &mut settings,
                            &mut output,
                        );
                    }

                    if footer.show_agent {
                        let preset = chip(ui, theme, "Agent: default", false, None, f32::INFINITY);
                        AgentControl::button("composer.agent.default", "Agent: default")
                            .disabled("agent presets are not built yet")
                            .attach(ui, &preset);
                    }

                    let modes = mode_entries(engines, &settings);
                    let room = ui.available_width() - right_width - gap;
                    if segment_width(ui, theme, &modes, footer.compact) <= room {
                        mode_segment(
                            ui,
                            theme,
                            &modes,
                            &mut settings,
                            &mut output,
                            footer.compact,
                        );
                    } else {
                        mode_menu(ui, theme, &modes, &mut settings, &mut output);
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let running = send_button_is_stop(session_ui);
                        let send_size = theme.sizes.send_btn;
                        let (rect, send) =
                            ui.allocate_exact_size(vec2(send_size, send_size), Sense::click());
                        let can_send = running
                            || (any_installed
                                && !session_ui.sending
                                && !session_ui.draft.trim().is_empty());
                        if running {
                            AgentControl::button("composer.stop", "Stop")
                                .action("session.interrupt")
                                .attach(ui, &send);
                        } else {
                            let reason = if !any_installed {
                                NO_ENGINE_REASON
                            } else if session_ui.sending {
                                "a message is already sending"
                            } else {
                                "type a message first"
                            };
                            AgentControl::button("composer.send", "Send")
                                .action("session.send")
                                .enabled(can_send, reason)
                                .attach(ui, &send);
                        }
                        let fill = if running {
                            c.error
                        } else if can_send {
                            c.primary_bg
                        } else {
                            c.border
                        };
                        ui.painter()
                            .circle_filled(rect.center(), send_size / 2.0, fill);
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            if running { "■" } else { "↑" },
                            font_semibold(theme.text.small),
                            c.primary_text,
                        );
                        if send.clicked() && can_send {
                            if running {
                                output.stop = true;
                            } else {
                                output.send = true;
                            }
                        }
                        let dots = ui.add(
                            egui::Button::new(RichText::new("⋯").color(c.text_muted))
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE),
                        );
                        AgentControl::button("composer.menu", "Session menu").attach(ui, &dots);
                        egui::Popup::menu(&dots)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .gap(4.0)
                            .frame(crate::sessions::popup_frame(theme))
                            .width(190.0)
                            .show(|ui| {
                                session_menu_contents(ui, theme, row, engines, &mut output.menu);
                            });
                        context_ring(ui, theme, session_ui, &settings);
                    });
                });
            });
    });

    if output.settings_changed {
        output.settings = Some(settings);
    }
    output
}
