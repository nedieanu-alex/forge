//! IDE right panel: the Agent conversation or the Heads panel.

use egui::{Align2, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Ui, vec2};
use forge_core::agent::SessionStatus;
use forge_core::{ProjectId, SessionId, now_ms};

use crate::agent::state::AgentState;
use crate::composer::{ComposerOutput, show_composer};
use crate::drive::AgentControl;
use crate::heads_panel::{HeadsAction, show_heads_panel};
use crate::theme::{Theme, font_medium, font_regular};
use crate::transcript::{TranscriptAction, show_transcript};

/// Right-panel tabs in canvas order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RightTab {
    #[default]
    Agent,
    Heads,
}

#[derive(Clone, Debug, Default)]
pub struct RightPanelOutput {
    pub composer: Option<(SessionId, ComposerOutput)>,
    pub approve_plan: Option<(SessionId, u32)>,
    pub rewind: Option<(SessionId, u32)>,
    pub new_session: bool,
    pub heads_actions: Vec<HeadsAction>,
}

fn tab(ui: &mut Ui, theme: &Theme, active: bool, id: &str, label: &str) -> bool {
    let c = theme.colors;
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        font_regular(theme.text.small),
        c.text_muted,
    );
    let size = vec2(galley.size().x + theme.space.s18, theme.sizes.small_btn);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if active {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme.radii.r6), c.selected);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        if active {
            font_medium(theme.text.small)
        } else {
            font_regular(theme.text.small)
        },
        if active { c.text_strong } else { c.text_muted },
    );
    AgentControl::tab(id, label)
        .selected(active)
        .attach(ui, &response);
    response.clicked()
}

fn fallback_row(session: SessionId) -> forge_core::agent::SessionRow {
    let now = now_ms();
    forge_core::agent::SessionRow {
        session: forge_core::Session {
            id: session,
            project: ProjectId(0),
            title: String::new(),
            created_at_ms: now,
        },
        status: SessionStatus::Idle,
        last_active_ms: now,
        checkpoint: None,
        settings: forge_core::agent::SessionSettings::default(),
    }
}

fn agent_panel(ui: &mut Ui, theme: &Theme, state: &mut AgentState, rect: Rect) -> RightPanelOutput {
    let c = theme.colors;
    let mut output = RightPanelOutput::default();
    let Some(session_id) = state.selected else {
        // Without a project the button opens the folder picker (the shell decides).
        let (title, button_label) = if state.project.is_some() {
            ("No session selected", "New session")
        } else {
            ("Open a folder to start", crate::copy::MENU_OPEN_FOLDER)
        };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            title,
            font_regular(theme.text.dense),
            c.text_muted,
        );
        let button_rect = Rect::from_center_size(
            rect.center() + vec2(0.0, theme.sizes.button),
            vec2(112.0, theme.sizes.button),
        );
        let response = ui.interact(
            button_rect,
            ui.scope_id().with("ide-start-session"),
            Sense::click(),
        );
        ui.painter().rect(
            button_rect,
            CornerRadius::same(theme.radii.r8),
            c.surface_2,
            Stroke::new(1.0, c.border_strong),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            button_rect.center(),
            Align2::CENTER_CENTER,
            button_label,
            font_regular(theme.text.small),
            c.text,
        );
        let control = AgentControl::button("ide.session.new", button_label);
        if state.project.is_some() {
            control.action("session.create").attach(ui, &response);
        } else {
            control.attach(ui, &response);
        }
        if response.clicked() {
            output.new_session = true;
        }
        return output;
    };

    let composer_height = 128.0;
    let transcript_rect = Rect::from_min_max(
        rect.min,
        Pos2::new(rect.right(), rect.bottom() - composer_height),
    );
    let composer_rect = Rect::from_min_max(
        Pos2::new(rect.left(), rect.bottom() - composer_height),
        rect.max,
    );
    let mut transcript_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(transcript_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    if let Some(session_ui) = state.selected_ui() {
        if session_ui.model.blocks().is_empty() {
            transcript_ui.painter().text(
                transcript_rect.center(),
                Align2::CENTER_CENTER,
                "What should we work on?",
                font_regular(theme.text.dense),
                c.text_muted,
            );
        } else {
            let shown = show_transcript(
                &mut transcript_ui,
                &mut session_ui.model,
                &mut session_ui.list,
                theme,
            );
            for action in shown.actions {
                match action {
                    TranscriptAction::ApprovePlan { turn } => {
                        output.approve_plan = Some((session_id, turn));
                    }
                    TranscriptAction::Rewind { checkpoint } => {
                        output.rewind = Some((session_id, checkpoint));
                    }
                }
            }
        }
    }

    let mut composer_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(composer_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    composer_ui.add_space(theme.space.s6);
    let row = state
        .sessions
        .iter()
        .find(|row| row.session.id == session_id)
        .cloned()
        .unwrap_or_else(|| fallback_row(session_id));
    let focus = state.focus_composer;
    state.focus_composer = false;
    let engines = state.engines.clone();
    let any_installed = state.any_engine_installed() || engines.is_empty();
    let heads = state.heads.get(&session_id).cloned();
    let model_updates = state.model_updates;
    let lists = state.agent_lists.clone();
    if let Some(session_ui) = state.selected_ui() {
        let composer = show_composer(
            &mut composer_ui,
            theme,
            &row,
            session_ui,
            &engines,
            model_updates,
            &lists,
            any_installed,
            focus,
            heads.as_ref(),
        );
        output.composer = Some((session_id, composer));
    }
    output
}

pub fn show_right_panel(
    ui: &mut Ui,
    theme: &Theme,
    rect: Rect,
    active: &mut RightTab,
    state: &mut AgentState,
    sample_mode: bool,
) -> RightPanelOutput {
    let c = theme.colors;
    ui.painter().rect_filled(rect, CornerRadius::ZERO, c.panel);
    ui.painter().vline(
        rect.left() + 0.5,
        rect.y_range(),
        Stroke::new(1.0, c.border),
    );
    let strip = Rect::from_min_max(
        rect.min,
        Pos2::new(rect.right(), rect.top() + theme.sizes.tab_bar),
    );
    let mut strip_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(strip)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    strip_ui.add_space(theme.space.s8);
    if tab(
        &mut strip_ui,
        theme,
        *active == RightTab::Agent,
        "ide.right.agent",
        "Agent",
    ) {
        *active = RightTab::Agent;
    }
    let heads_label = if sample_mode { "Heads · 2" } else { "Heads" };
    if tab(
        &mut strip_ui,
        theme,
        *active == RightTab::Heads,
        "ide.right.heads",
        heads_label,
    ) {
        *active = RightTab::Heads;
    }
    strip_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.add_space(theme.space.s8);
        if let Some(selected) = state.selected
            && let Some(row) = state.sessions.iter().find(|row| row.session.id == selected)
        {
            let response = ui.label(
                RichText::new(format!("{} ⌄", row.session.title))
                    .font(font_regular(theme.text.meta))
                    .color(c.text_muted),
            );
            AgentControl::button("ide.session.title", row.session.title.as_str())
                .disabled("The session switcher is not built yet; use Sessions in the activity bar")
                .attach(ui, &response);
        }
    });
    ui.painter().hline(
        rect.x_range(),
        strip.bottom() - 0.5,
        Stroke::new(1.0, c.border),
    );
    let body = Rect::from_min_max(Pos2::new(rect.left(), strip.bottom()), rect.max);
    match *active {
        RightTab::Agent => {
            let mut body_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(body)
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            agent_panel(&mut body_ui, theme, state, body)
        }
        RightTab::Heads => {
            let mut body_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(body)
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            if sample_mode {
                crate::sample::sample_heads(&mut body_ui, theme);
                RightPanelOutput::default()
            } else {
                let heads_actions = show_heads_panel(&mut body_ui, theme, state);
                RightPanelOutput {
                    heads_actions,
                    ..RightPanelOutput::default()
                }
            }
        }
    }
}
