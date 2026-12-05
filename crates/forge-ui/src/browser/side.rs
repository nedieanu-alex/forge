use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use forge_core::browser::{BrowserStep, StepOutcome, TabId, TabOwner};

use super::{BrowserAction, BrowserOutput, BrowserPane, clock_hms, steer_status};
use crate::drive::AgentControl;
use crate::theme::{Theme, font_regular, font_semibold};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepAuthor {
    Agent,
    You,
}

pub fn step_author(step: &BrowserStep) -> StepAuthor {
    if step.outcome == StepOutcome::User {
        StepAuthor::You
    } else {
        StepAuthor::Agent
    }
}

pub fn current_agent_step(steps: &[BrowserStep], tab: TabId) -> Option<&BrowserStep> {
    steps
        .iter()
        .rev()
        .find(|step| step.tab == tab && step_author(step) == StepAuthor::Agent)
}

pub fn show_side(ui: &mut Ui, theme: &Theme, pane: &mut BrowserPane, out: &mut BrowserOutput) {
    let c = theme.colors;
    let width = ui.max_rect().width();
    ui.add_space(theme.space.s14);
    ui.horizontal(|ui| {
        ui.add_space(theme.space.s16);
        ui.label(
            RichText::new("WHAT THE AGENT IS DOING")
                .font(font_semibold(theme.text.micro))
                .color(c.text_muted),
        );
    });
    ui.add_space(theme.space.s6);
    let selected_session = pane.selected_tab().and_then(|tab| match tab.owner {
        TabOwner::Agent { session } => Some(session),
        TabOwner::User => None,
    });
    let current = pane
        .view
        .steps
        .iter()
        .rev()
        .find(|step| step_author(step) == StepAuthor::Agent)
        .map(|step| step.what.clone())
        .unwrap_or_else(|| "No agent steps yet.".to_owned());
    ui.horizontal(|ui| {
        ui.add_space(theme.space.s16);
        ui.label(
            RichText::new(current)
                .font(font_regular(theme.text.base))
                .color(c.text),
        );
    });
    ui.add_space(theme.space.s14);
    ui.painter().hline(
        ui.max_rect().x_range(),
        ui.cursor().top(),
        Stroke::new(1.0, c.border),
    );

    let steps_rect = egui::Rect::from_min_max(
        ui.cursor().min,
        egui::pos2(
            ui.max_rect().right(),
            ui.max_rect().bottom() - theme.sizes.browser_steer,
        ),
    );
    let mut steps_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(steps_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    steps_ui.shrink_clip_rect(steps_rect);
    steps_ui.add_space(theme.space.s12);
    egui::ScrollArea::vertical().show(&mut steps_ui, |ui| {
        for step in &pane.view.steps {
            ui.horizontal(|ui| {
                ui.add_space(theme.space.s16);
                ui.label(
                    RichText::new(clock_hms(step.at_ms))
                        .font(egui::FontId::monospace(theme.text.micro))
                        .color(c.text_muted),
                );
                let color = match step.outcome {
                    StepOutcome::Ok => c.ok,
                    StepOutcome::Info => c.step_info,
                    StepOutcome::Failed => c.error,
                    StepOutcome::User => c.border_focus,
                };
                let (dot, _) = ui.allocate_exact_size(
                    egui::vec2(theme.sizes.chip_dot_large, theme.sizes.chip_dot_large),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .circle_filled(dot.center(), theme.sizes.chip_dot_large / 2.0, color);
                match step_author(step) {
                    StepAuthor::Agent => {
                        ui.label(
                            RichText::new(format!("{} {}", step.tool, step.what))
                                .font(font_regular(theme.text.dense))
                                .color(c.text_2),
                        );
                    }
                    StepAuthor::You => {
                        ui.label(
                            RichText::new("You")
                                .font(font_semibold(theme.text.dense))
                                .color(c.text),
                        );
                        ui.label(
                            RichText::new(&step.what)
                                .font(font_regular(theme.text.dense))
                                .color(c.text_2),
                        );
                    }
                }
            });
            ui.add_space(theme.space.s8);
        }
    });

    let steer_top = egui::pos2(
        ui.max_rect().left(),
        ui.max_rect().bottom() - theme.sizes.browser_steer,
    );
    ui.painter().hline(
        ui.max_rect().x_range(),
        steer_top.y,
        Stroke::new(1.0, c.border),
    );
    let steer_rect = egui::Rect::from_min_max(steer_top, ui.max_rect().max);
    let mut steer_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(steer_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    steer_ui.shrink_clip_rect(steer_rect);
    steer_ui.add_space(theme.space.s12);
    steer_ui.horizontal(|ui| {
        ui.add_space(theme.space.s16);
        ui.label(
            RichText::new("Steer the agent — it reads this before its next step")
                .font(font_regular(theme.text.small))
                .color(c.text_muted),
        );
    });
    steer_ui.add_space(theme.space.s8);
    steer_ui.horizontal(|ui| {
        ui.add_space(theme.space.s16);
        let edit_width = width - theme.space.s16 * 2.0;
        Frame::new()
            .fill(c.surface)
            .stroke(Stroke::new(1.0, c.border_focus))
            .corner_radius(CornerRadius::same(theme.radii.r10))
            .inner_margin(Margin::symmetric(
                theme.space.s12 as i8,
                theme.space.s8 as i8,
            ))
            .show(ui, |ui| {
                ui.set_width(edit_width - theme.space.s12 * 2.0);
                let response = ui.add(
                    egui::TextEdit::singleline(&mut pane.steer_draft)
                        .hint_text("e.g. also test on 390 px width")
                        .frame(egui::Frame::NONE)
                        .font(font_regular(theme.text.base))
                        .text_color(c.text),
                );
                let control = AgentControl::text_input("browser.steer", "Steer the agent");
                if selected_session.is_some() {
                    control.attach(ui, &response);
                } else {
                    control
                        .disabled("select an agent tab to steer its session")
                        .attach(ui, &response);
                }
                if response.lost_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter))
                    && !pane.steer_draft.trim().is_empty()
                    && let Some(session) = selected_session
                {
                    out.actions.push(BrowserAction::Steer {
                        session,
                        text: pane.steer_draft.trim().to_owned(),
                    });
                    pane.steer_draft.clear();
                    pane.steer_reads.remove(&session);
                }
            });
    });
    steer_ui.add_space(theme.space.s6);
    steer_ui.horizontal(|ui| {
        ui.add_space(theme.space.s16);
        ui.label(
            RichText::new(steer_status(
                selected_session.and_then(|session| pane.steer_reads.get(&session).copied()),
            ))
            .font(font_regular(theme.text.micro))
            .color(c.text_muted),
        );
    });
    steer_ui.add_space(theme.space.s8);
    steer_ui.horizontal(|ui| {
        ui.add_space(theme.space.s16);
        ui.label(
            RichText::new("Saved sign-ins: none yet")
                .font(font_regular(theme.text.micro))
                .color(c.text_muted),
        );
    });
}
