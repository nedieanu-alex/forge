//! The Heads panel: live Hydra head cards fed by daemon head and engine events.

use egui::{Color32, CornerRadius, Frame, Key, Margin, RichText, Sense, Stroke, Ui, vec2};

use forge_core::SessionId;
use forge_core::hydra::{HeadCall, HeadId, HeadPhase};

use crate::agent::state::AgentState;
use crate::drive::AgentControl;
use crate::heads::lines::HeadLineKind;
use crate::heads::model::{HeadUi, HeadsModel, head_display_name};
use crate::theme::{Theme, font_regular, font_semibold};

/// Canvas height of a head card's live log.
const HEAD_LOG_HEIGHT: f32 = 118.0;
/// Canvas height of one log row.
const HEAD_LOG_ROW: f32 = 17.0;

/// The heads panel's empty-state copy, so tests can pin it.
pub const HEADS_EMPTY_TITLE: &str = "No heads yet.";
/// Empty copy for a pair-led session before the lead spawns its first head.
pub const HEADS_WAITING_TITLE: &str = "The lead spawns heads when it needs them.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeadsAction {
    Interrupt {
        lead: SessionId,
        head: HeadId,
    },
    Send {
        lead: SessionId,
        head: HeadId,
        message: String,
    },
    Diff {
        lead: SessionId,
        head: HeadId,
    },
    Open {
        lead: SessionId,
        head: HeadId,
    },
    Close {
        lead: SessionId,
        head: HeadId,
    },
}

/// Map a UI action to the user-scoped daemon call. There is no merge action: the contract
/// keeps merge lead-only, which is why the diff view says the lead merges.
pub fn head_action_call(action: &HeadsAction) -> Option<HeadCall> {
    match *action {
        HeadsAction::Interrupt { head, .. } => Some(HeadCall::Interrupt { head }),
        HeadsAction::Send {
            head, ref message, ..
        } => Some(HeadCall::Send {
            head,
            message: message.clone(),
        }),
        HeadsAction::Diff { head, .. } => Some(HeadCall::Diff { head }),
        HeadsAction::Open { head, .. } => Some(HeadCall::Open { head }),
        HeadsAction::Close { head, .. } => Some(HeadCall::Close {
            head,
            discard: false,
        }),
    }
}

fn phase_dot(theme: &Theme, head: &HeadUi) -> Color32 {
    let c = theme.colors;
    if head.row.merged || head.row.phase == HeadPhase::Closed {
        return c.text_disabled;
    }
    match head.row.phase {
        HeadPhase::Running => c.ok,
        HeadPhase::Paused => c.warn,
        HeadPhase::Done => c.review,
        HeadPhase::Failed | HeadPhase::Escaped => c.error,
        HeadPhase::Closed => c.text_disabled,
    }
}

fn line_colour(theme: &Theme, kind: HeadLineKind) -> Color32 {
    let c = theme.colors;
    match kind {
        HeadLineKind::Thinking => c.thinking,
        HeadLineKind::Tool => c.text_2,
        HeadLineKind::Success => c.ok,
        HeadLineKind::Error => c.error,
        HeadLineKind::Notice => c.text_muted,
    }
}

fn spec_text(head: &HeadUi, engines: &[forge_core::ipc::EngineInfo]) -> String {
    let engine = crate::composer::agent_picker::agent_short_name(
        engines,
        head.row.spec.engine,
        head.row.spec.agent.as_ref(),
    );
    let mut parts = vec![engine];
    if let Some(model) = &head.row.spec.model {
        parts.push(model.as_str().to_owned());
    }
    if let Some(effort) = &head.row.spec.effort {
        parts.push(effort.as_str().to_owned());
    }
    parts.join(" · ")
}

fn card_frame(theme: &Theme, border: Color32, dimmed: bool) -> Frame {
    Frame::new()
        .fill(if dimmed {
            theme.colors.panel
        } else {
            theme.colors.seg_bg
        })
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(theme.radii.r9))
        .inner_margin(Margin::symmetric(0, 0))
        .outer_margin(Margin::symmetric(10, 5))
}

fn role_chip(ui: &mut Ui, theme: &Theme, role: &str) {
    let c = theme.colors;
    Frame::new()
        .fill(c.surface)
        .stroke(Stroke::new(1.0, c.border_strong))
        .corner_radius(CornerRadius::same(theme.radii.r6))
        .inner_margin(Margin::symmetric(6, 0))
        .show(ui, |ui| {
            ui.label(
                RichText::new(role)
                    .font(font_regular(theme.text.chip_small))
                    .color(c.text_2),
            );
        });
}

fn small_button(
    ui: &mut Ui,
    theme: &Theme,
    agent_id: String,
    label: &str,
    off: Option<&str>,
    protected: bool,
) -> egui::Response {
    let c = theme.colors;
    let enabled = off.is_none();
    let response = ui.add_enabled(
        enabled,
        egui::Button::new(
            RichText::new(label)
                .font(font_regular(theme.text.small))
                .color(if enabled { c.text } else { c.text_disabled }),
        )
        .fill(c.surface_2)
        .stroke(Stroke::new(1.0, c.border_strong))
        .corner_radius(CornerRadius::same(theme.radii.r7))
        .min_size(vec2(0.0, 24.0)),
    );
    let control = AgentControl::button(agent_id, label).enabled(enabled, off.unwrap_or_default());
    if protected {
        control.protected().attach(ui, &response);
    } else {
        control.attach(ui, &response);
    }
    response
}

fn state_sentence(phase: HeadPhase) -> Option<&'static str> {
    match phase {
        HeadPhase::Paused => Some("Paused. Send a message to resume."),
        HeadPhase::Done => Some("Done. The lead reviews and merges."),
        HeadPhase::Failed => Some("The turn failed. The lead was told."),
        HeadPhase::Escaped => Some("Escaped its worktree. Merge is refused."),
        HeadPhase::Closed => Some("Closed."),
        HeadPhase::Running => None,
    }
}

fn head_card(
    ui: &mut Ui,
    theme: &Theme,
    lead: SessionId,
    head: &mut HeadUi,
    engines: &[forge_core::ipc::EngineInfo],
    actions: &mut Vec<HeadsAction>,
) {
    let c = theme.colors;
    let dimmed = matches!(head.row.phase, HeadPhase::Closed) || head.row.merged;
    let border = if head.row.phase == HeadPhase::Running {
        c.border_focus
    } else {
        c.border
    };
    let card = card_frame(theme, border, dimmed).show(ui, |ui| {
        ui.set_width(ui.available_width().max(80.0));
        Frame::new()
            .fill(c.surface_2)
            .inner_margin(Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    let (dot_rect, _) = ui.allocate_exact_size(vec2(7.0, 7.0), Sense::hover());
                    ui.painter()
                        .circle_filled(dot_rect.center(), 3.5, phase_dot(theme, head));
                    ui.label(
                        RichText::new(head_display_name(&head.row))
                            .font(font_semibold(theme.text.dense))
                            .color(if dimmed { c.text_muted } else { c.text }),
                    );
                    role_chip(ui, theme, head.row.role.as_str());
                    ui.label(
                        RichText::new(spec_text(head, engines))
                            .font(font_regular(theme.text.meta))
                            .color(if dimmed {
                                c.text_disabled
                            } else {
                                c.text_muted
                            }),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("−{}", head.row.removed))
                                .monospace()
                                .size(theme.text.micro)
                                .color(c.error),
                        );
                        ui.label(
                            RichText::new(format!("+{}", head.row.added))
                                .monospace()
                                .size(theme.text.micro)
                                .color(c.ok),
                        );
                    });
                });
            });
        ui.painter().hline(
            ui.max_rect().x_range(),
            ui.cursor().top() + 0.5,
            Stroke::new(1.0, c.border),
        );
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            ui.label(
                RichText::new("Now:")
                    .font(font_regular(theme.text.meta))
                    .color(c.text_muted),
            );
            ui.label(
                RichText::new(head.row.now.as_deref().unwrap_or("waiting"))
                    .font(font_regular(theme.text.meta))
                    .color(if dimmed { c.text_disabled } else { c.text }),
            );
        });
        if let Some(sentence) = state_sentence(head.row.phase) {
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                ui.label(
                    RichText::new(sentence)
                        .font(font_regular(theme.text.meta))
                        .color(if head.row.phase == HeadPhase::Escaped {
                            c.error
                        } else {
                            c.text_muted
                        }),
                );
            });
        }
        ui.add_space(4.0);
        // Canvas: a fixed 118 px log of 17 px single-line rows (about 7 lines), newest kept in
        // view. A horizontal row here would cap the scroll area at one row's height. A head with
        // no output yet gets no empty box (the canvas's waiting card is one line).
        if !head.lines.lines().is_empty() {
            Frame::new()
                .inner_margin(Margin {
                    left: 10,
                    right: 10,
                    top: 0,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let width = ui.available_width();
                    egui::ScrollArea::vertical()
                        .id_salt(("head-lines", head.row.id))
                        .max_height(HEAD_LOG_HEIGHT)
                        .min_scrolled_height(HEAD_LOG_HEIGHT)
                        .auto_shrink([false, false])
                        .stick_to_bottom(true)
                        .show_rows(ui, HEAD_LOG_ROW, head.lines.lines().len(), |ui, rows| {
                            for line in &head.lines.lines()[rows] {
                                ui.allocate_ui_with_layout(
                                    vec2(width, HEAD_LOG_ROW),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&line.text)
                                                    .monospace()
                                                    .size(theme.text.micro)
                                                    .color(line_colour(theme, line.kind)),
                                            )
                                            .truncate(),
                                        );
                                    },
                                );
                            }
                        });
                });
        }
        ui.add_space(5.0);
        ui.painter().hline(
            ui.max_rect().x_range(),
            ui.cursor().top() + 0.5,
            Stroke::new(1.0, c.border),
        );
        ui.add_space(5.0);
        let hid = head.row.id.0;
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            ui.spacing_mut().item_spacing.x = 6.0;
            let running = head.row.phase == HeadPhase::Running;
            let paused = head.row.phase == HeadPhase::Paused;
            let interrupt_label = if paused {
                "▶ Resume"
            } else {
                "❚❚ Interrupt"
            };
            let (interrupt_id, interrupt_off) = if paused {
                (format!("head.resume:{hid}"), None)
            } else {
                (
                    format!("head.stop:{hid}"),
                    (!running).then_some("the head is not running"),
                )
            };
            if small_button(
                ui,
                theme,
                interrupt_id,
                interrupt_label,
                interrupt_off,
                false,
            )
            .clicked()
            {
                if running {
                    actions.push(HeadsAction::Interrupt {
                        lead,
                        head: head.row.id,
                    });
                } else {
                    // A paused head resumes through Message; open the inline input so the user
                    // can choose what it should do next rather than inventing a prompt.
                    head.message_open = true;
                }
            }
            let message_off = dimmed.then_some("the head is closed");
            if small_button(
                ui,
                theme,
                format!("head.message:{hid}"),
                "Message",
                message_off,
                false,
            )
            .clicked()
            {
                head.message_open = !head.message_open;
            }
            if small_button(ui, theme, format!("head.diff:{hid}"), "Diff", None, false).clicked() {
                actions.push(HeadsAction::Diff {
                    lead,
                    head: head.row.id,
                });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(10.0);
                let open_off = head
                    .row
                    .branch
                    .is_none()
                    .then_some("the head has no branch yet");
                if small_button(
                    ui,
                    theme,
                    format!("head.open:{hid}"),
                    "Open ↗",
                    open_off,
                    true,
                )
                .clicked()
                {
                    actions.push(HeadsAction::Open {
                        lead,
                        head: head.row.id,
                    });
                }
            });
        });
        if head.message_open {
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                let width = (ui.available_width() - 66.0).max(80.0);
                let edit = egui::TextEdit::singleline(&mut head.message_draft)
                    .hint_text(RichText::new("Message this head…").color(c.text_disabled))
                    .desired_width(width)
                    .font(font_regular(theme.text.small));
                let response = ui.add(edit);
                AgentControl::text_input(format!("head.message.text:{hid}"), "Message this head")
                    .attach(ui, &response);
                let enter =
                    response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                let can_send = !head.message_draft.trim().is_empty();
                let send_off = (!can_send).then_some("type a message first");
                let send = small_button(
                    ui,
                    theme,
                    format!("head.send:{hid}"),
                    "Send",
                    send_off,
                    false,
                );
                if send.clicked() || (enter && can_send) {
                    actions.push(HeadsAction::Send {
                        lead,
                        head: head.row.id,
                        message: head.message_draft.trim().to_owned(),
                    });
                    head.message_draft.clear();
                    head.message_open = false;
                }
            });
        }
        ui.add_space(7.0);
    });
    AgentControl::row(
        format!("head.row:{}", head.row.id.0),
        head_display_name(&head.row),
    )
    .attach(ui, &card.response);
}

fn empty_panel(ui: &mut Ui, theme: &Theme, pair_on: bool) {
    let c = theme.colors;
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(if pair_on {
                HEADS_WAITING_TITLE
            } else {
                HEADS_EMPTY_TITLE
            })
            .size(theme.text.dense)
            .color(c.text_muted),
        );
        if !pair_on {
            ui.add_space(4.0);
            ui.label(
                RichText::new("Pick Hydra on the agent chip in the composer;\nthe lead then spawns heads here.")
                    .size(theme.text.small)
                    .color(c.text_disabled),
            );
        }
    });
}

fn selected_pair_label(state: &AgentState, lead: SessionId) -> Option<String> {
    state
        .heads
        .get(&lead)
        .and_then(|model| model.pair().map(|pair| pair.label.clone()))
        .or_else(|| {
            state
                .sessions
                .iter()
                .find(|row| row.session.id == lead)
                .and_then(|row| row.settings.pair.as_ref())
                .and_then(forge_core::hydra::builtin_recipe)
                .map(|pair| pair.label.clone())
        })
}

/// Draw the heads panel body and return card actions for the shell to send through the port.
pub fn show_heads_panel(ui: &mut Ui, theme: &Theme, state: &mut AgentState) -> Vec<HeadsAction> {
    let c = theme.colors;
    let mut actions = Vec::new();
    let lead = state.selected;
    let pair_on = lead
        .and_then(|lead| state.sessions.iter().find(|row| row.session.id == lead))
        .and_then(|row| row.settings.pair.as_ref())
        .is_some();
    let pair_label = lead.and_then(|lead| selected_pair_label(state, lead));

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.label(
            RichText::new("Heads")
                .font(font_semibold(theme.text.dense))
                .color(c.text),
        );
        if pair_on && let Some(lead) = lead {
            let empty = HeadsModel::default();
            let model = state.heads.get(&lead).unwrap_or(&empty);
            ui.label(
                RichText::new(format!(
                    "{} running · {} waiting",
                    model.running_count(),
                    model.waiting_count()
                ))
                .font(font_regular(theme.text.small))
                .color(c.text_muted),
            );
        } else if !pair_on {
            ui.label(
                RichText::new("none")
                    .size(theme.text.meta)
                    .color(c.text_muted),
            );
        }
        if let Some(label) = pair_label {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(10.0);
                Frame::new()
                    .fill(c.surface)
                    .stroke(Stroke::new(1.0, c.border_strong))
                    .corner_radius(CornerRadius::same(theme.radii.r6))
                    .inner_margin(Margin::symmetric(7, 2))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("Hydra: {label}"))
                                .font(font_regular(theme.text.chip_small))
                                .color(c.text_2),
                        );
                    });
            });
        }
    });
    ui.add_space(4.0);
    ui.painter().hline(
        ui.max_rect().x_range(),
        ui.cursor().top() + 0.5,
        Stroke::new(1.0, c.border),
    );
    ui.add_space(5.0);

    let Some(lead) = lead else {
        empty_panel(ui, theme, false);
        return actions;
    };
    let engines = &state.engines;
    let Some(model) = state.heads.get_mut(&lead) else {
        empty_panel(ui, theme, pair_on);
        return actions;
    };
    if model.rows().next().is_none() {
        empty_panel(ui, theme, pair_on);
        return actions;
    }
    egui::ScrollArea::vertical()
        .id_salt("heads-panel-cards")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for head in model.rows_mut() {
                head_card(ui, theme, lead, head, engines, &mut actions);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.label(
                    RichText::new(
                        "Every head reports to the lead. Interrupt pauses and tells the lead.",
                    )
                    .font(font_regular(theme.text.meta))
                    .color(c.text_disabled),
                );
            });
        });
    actions
}
