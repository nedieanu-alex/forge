use egui::{CornerRadius, RichText, Sense, Stroke, Ui, vec2};
use forge_core::browser::{BrowserTabView, Control, ControlCmd, TabOwner};

use super::{BrowserAction, BrowserOutput, BrowserPane, current_agent_step};
use crate::drive::AgentControl;
use crate::theme::{Theme, font_medium, font_regular, font_semibold};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlButtons {
    pub pause_resume: Option<(&'static str, ControlCmd)>,
    pub takeover_handback: Option<(&'static str, ControlCmd)>,
    pub stop: bool,
    pub restart: bool,
}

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

pub fn control_label(control: Control) -> &'static str {
    match control {
        Control::Agent => "Agent is driving",
        Control::Paused => "Paused",
        Control::User => "You are driving",
        Control::Stopped => "Stopped",
    }
}

pub(crate) fn button(
    ui: &mut Ui,
    theme: &Theme,
    label: &str,
    primary: bool,
    danger: bool,
) -> egui::Response {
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

pub fn control_detail(control: Control) -> &'static str {
    match control {
        Control::Agent => "",
        Control::Paused => "the agent waits before its next browser step",
        Control::User => "the page is yours; the agent waits",
        Control::Stopped => "browser use is revoked for this session",
    }
}

pub fn banner_shown(tab: Option<&BrowserTabView>, notice: Option<&str>) -> bool {
    notice.is_some() || tab.is_some_and(|tab| matches!(tab.owner, TabOwner::Agent { .. }))
}

pub fn show_banner(
    ui: &mut Ui,
    theme: &Theme,
    pane: &mut BrowserPane,
    tab: Option<&BrowserTabView>,
    out: &mut BrowserOutput,
) {
    let agent_tab = tab.filter(|tab| matches!(tab.owner, TabOwner::Agent { .. }));
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.add_space(theme.space.s14);
        if let Some(tab) = agent_tab {
            control_row(ui, theme, tab, out);
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_space(theme.space.s14);
            state_text(ui, theme, pane, agent_tab);
        });
    });
}

fn control_agent_id(cmd: ControlCmd) -> &'static str {
    match cmd {
        ControlCmd::Pause => "browser.control.pause",
        ControlCmd::Resume => "browser.control.resume",
        ControlCmd::TakeOver => "browser.control.take_over",
        ControlCmd::HandBack => "browser.control.hand_back",
        ControlCmd::Stop => "browser.control.stop",
        ControlCmd::Restart => "browser.control.restart",
    }
}

fn control_button(
    ui: &mut Ui,
    theme: &Theme,
    label: &str,
    style: (bool, bool),
    cmd: ControlCmd,
) -> bool {
    let response = button(ui, theme, label, style.0, style.1);
    AgentControl::button(control_agent_id(cmd), label)
        .protected()
        .attach(ui, &response);
    response.clicked()
}

fn control_row(ui: &mut Ui, theme: &Theme, tab: &BrowserTabView, out: &mut BrowserOutput) {
    let buttons = control_buttons(tab.control);
    if buttons.stop {
        if control_button(ui, theme, "Stop", (false, true), ControlCmd::Stop) {
            out.actions.push(BrowserAction::Control {
                tab: tab.id,
                cmd: ControlCmd::Stop,
            });
        }
        ui.add_space(theme.space.s6);
    }
    if buttons.restart {
        if control_button(ui, theme, "Resume", (true, false), ControlCmd::Restart) {
            out.actions.push(BrowserAction::Control {
                tab: tab.id,
                cmd: ControlCmd::Restart,
            });
        }
        ui.add_space(theme.space.s6);
    }
    if let Some((label, cmd)) = buttons.takeover_handback {
        if control_button(ui, theme, label, (true, false), cmd) {
            out.actions
                .push(BrowserAction::Control { tab: tab.id, cmd });
        }
        ui.add_space(theme.space.s6);
    }
    if let Some((label, cmd)) = buttons.pause_resume
        && control_button(ui, theme, label, (false, false), cmd)
    {
        out.actions
            .push(BrowserAction::Control { tab: tab.id, cmd });
    }
    ui.add_space(theme.space.s10);
}

fn state_text(ui: &mut Ui, theme: &Theme, pane: &BrowserPane, tab: Option<&BrowserTabView>) {
    let c = theme.colors;
    if let Some(notice) = &pane.blocked_notice {
        ui.add(
            egui::Label::new(
                RichText::new(notice)
                    .font(font_regular(theme.text.dense))
                    .color(c.error),
            )
            .truncate(),
        );
        return;
    }
    let Some(tab) = tab else {
        return;
    };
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
    ui.label(
        RichText::new(control_label(tab.control))
            .font(font_regular(theme.text.dense))
            .color(c.text_muted),
    );
    let detail = match tab.control {
        Control::Agent => {
            current_agent_step(&pane.view.steps, tab.id).map(|step| step.what.clone())
        }
        control => Some(control_detail(control).to_owned()),
    };
    if let Some(detail) = detail {
        ui.add_space(theme.space.s6);
        ui.add(
            egui::Label::new(
                RichText::new(format!("· {detail}"))
                    .font(font_regular(theme.text.dense))
                    .color(c.text_2),
            )
            .truncate(),
        );
    }
}
