//! Sample data for headless tests and screenshots. It is never loaded by the real app.
//!
//! The sample session is a folded event stream, so screenshots exercise the real
//! transcript rendering. All names and messages are sample data.

use std::path::PathBuf;

use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use forge_core::agent::{
    AgentEvent, AgentMode, SessionRow, SessionSettings, SessionStatus, TurnId,
};
use forge_core::engine::{EngineEvent, EngineKind, ToolSummary, TurnEnd};
use forge_core::ipc::EngineInfo;
use forge_core::{Event, EventSeq, Project, ProjectId, Session, SessionId, Topic};

use crate::agent::state::AgentState;
use crate::theme::{Theme, font_regular, font_semibold};

fn session(id: i64, title: &str, status: SessionStatus, checkpoint: Option<u32>) -> SessionRow {
    SessionRow {
        session: Session {
            id: SessionId(id),
            project: ProjectId(1),
            title: title.to_owned(),
            created_at_ms: 1_760_000_000_000 + id,
        },
        status,
        last_active_ms: 1_760_000_100_000 + id,
        checkpoint,
        settings: SessionSettings::default(),
    }
}

fn engines() -> Vec<EngineInfo> {
    let capabilities = forge_core::engine::Capabilities {
        streaming_text: true,
        thinking: true,
        tool_calls: true,
        usage: true,
        exact_cost: true,
        resume: true,
        plan_usage: false,
        effort: true,
    };
    vec![
        EngineInfo {
            kind: EngineKind::Claude,
            command: "claude".to_owned(),
            installed: true,
            version: Some("2.0.1".to_owned()),
            capabilities,
            model_choices: vec![
                forge_core::agent::ModelChoice::Default,
                forge_core::agent::ModelChoice::Model {
                    model: forge_core::agent::ModelId::try_from("opus".to_owned())
                        .unwrap_or_else(|_| unreachable!("static valid id")),
                },
            ],
        },
        EngineInfo {
            kind: EngineKind::Codex,
            command: "codex".to_owned(),
            installed: false,
            version: None,
            capabilities,
            model_choices: vec![],
        },
    ]
}

fn agent_event(seq: i64, session: SessionId, event: &AgentEvent) -> Event {
    Event {
        seq: EventSeq(seq.max(0) as u64),
        at_ms: 1_760_000_200_000 + seq,
        topic: Topic::session(session),
        kind: event.store_kind().to_owned(),
        payload: serde_json::to_value(event).unwrap_or(serde_json::Value::Null),
    }
}

fn engine_event(seq: i64, session: SessionId, event: &EngineEvent) -> Event {
    Event {
        seq: EventSeq(seq.max(0) as u64),
        at_ms: 1_760_000_200_000 + seq,
        topic: Topic::session(session),
        kind: event.store_kind().to_owned(),
        payload: serde_json::to_value(event).unwrap_or(serde_json::Value::Null),
    }
}

/// The folded sample session: a plan turn with tool calls, a plan card and a checkpoint.
fn sample_events(session: SessionId) -> Vec<Event> {
    let turn = TurnId(1);
    let model = forge_core::agent::ModelId::try_from("opus".to_owned()).ok();
    let started = AgentEvent::TurnStarted {
        turn,
        n: 1,
        mode: AgentMode::Plan,
        engine: EngineKind::Claude,
        model,
        effort: None,
        prompt: "Add pagination to the blog list, 10 posts per page, with tests. Keep the URL shareable. Give each part its own head.".to_owned(),
        attachments: vec![],
        approves_plan: None,
    };
    let tool = EngineEvent::ToolCallStarted {
        id: "t1".to_owned(),
        name: "Read".to_owned(),
        input_summary: ToolSummary::truncate("src/lib/posts.ts"),
    };
    let tool_end = EngineEvent::ToolCallEnded {
        id: "t1".to_owned(),
        is_error: false,
        output_summary: None,
    };
    let text = EngineEvent::TextFinal {
        text: "The list comes from getPosts() in src/lib/posts.ts. Plan:

1. Paged query and ?page= param
2. Pager component and tests
3. Review both diffs, run checks, merge"
            .to_owned(),
    };
    let usage = forge_core::engine::TokenUsage {
        input_tokens: Some(12_400),
        output_tokens: Some(820),
        cache_read_tokens: None,
        cache_write_tokens: None,
        cost_usd_micros: Some(31_000),
    };
    let ended = AgentEvent::TurnEnded {
        turn,
        end: TurnEnd::Completed { exit_code: Some(0) },
        usage,
    };
    let checkpoint = AgentEvent::CheckpointCreated {
        n: 4,
        tracked: true,
    };
    vec![
        agent_event(1, session, &started),
        engine_event(2, session, &tool),
        engine_event(3, session, &tool_end),
        engine_event(4, session, &text),
        agent_event(5, session, &ended),
        agent_event(6, session, &checkpoint),
    ]
}

/// The sample agent state for `--screenshot` and headless shell tests.
#[allow(clippy::field_reassign_with_default)]
pub fn sample_state() -> AgentState {
    let mut state = AgentState::default();
    state.project = Some(Project {
        id: ProjectId(1),
        root: PathBuf::from("sample-project"),
        name: "nedware-v2".to_owned(),
        created_at_ms: 1_760_000_000_000,
    });
    state.branch = Some("main".to_owned());
    state.sessions = vec![
        session(1, "Blog pagination", SessionStatus::Running, Some(4)),
        session(2, "Admin login flow", SessionStatus::PlanWaiting, Some(2)),
        session(3, "Contact validation", SessionStatus::Idle, Some(1)),
        session(4, "Hero redesign", SessionStatus::Idle, None),
        session(5, "Sitemap and robots.txt", SessionStatus::Idle, None),
        session(6, "Footer links", SessionStatus::Idle, None),
    ];
    state.selected = Some(SessionId(1));
    state.engines = engines();
    let events = sample_events(SessionId(1));
    for event in &events {
        state.apply(&crate::agent::port::PortEvent::Daemon(event.clone()));
    }
    // The sample plan waits for approval, like the canvas.
    if let Some(ui) = state.session_ui.get_mut(&SessionId(1)) {
        ui.plan_waiting = Some(1);
    }
    state
}

/// The sample heads cards (screenshots only; the real panel is the empty state).
pub fn sample_heads(ui: &mut Ui, theme: &Theme) {
    let c = theme.colors;
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.label(
            RichText::new("Heads")
                .font(font_semibold(theme.text.dense))
                .color(c.text),
        );
        ui.label(
            RichText::new("2 running · 1 waiting")
                .size(theme.text.meta)
                .color(c.text_muted),
        );
    });
    ui.add_space(8.0);
    head_card(ui, theme, "Head 1", "worker", "building", c.ok);
    head_card(ui, theme, "Head 2", "tester", "testing", c.ok);
    head_card(
        ui,
        theme,
        "Verifier",
        "reviewer",
        "starts after merge",
        c.review,
    );
}

fn head_card(ui: &mut Ui, theme: &Theme, name: &str, role: &str, now: &str, dot: Color32) {
    let c = theme.colors;
    Frame::new()
        .fill(c.card_bg())
        .stroke(Stroke::new(1.0, c.border))
        .corner_radius(CornerRadius::same(theme.radii.r9))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width() - 24.0);
            ui.horizontal(|ui| {
                ui.painter().circle_filled(
                    ui.cursor().min + egui::vec2(theme.sizes.chip_dot, 8.0),
                    theme.sizes.chip_dot / 2.0,
                    dot,
                );
                ui.add_space(theme.sizes.chip_dot + 4.0);
                ui.label(
                    RichText::new(name)
                        .font(font_semibold(theme.text.dense))
                        .color(c.text),
                );
                ui.label(
                    RichText::new(role)
                        .font(font_regular(theme.text.meta))
                        .color(c.text_muted),
                );
            });
            ui.label(
                RichText::new(format!("Now: {now}"))
                    .font(font_regular(theme.text.small))
                    .color(c.text_muted),
            );
        });
    ui.add_space(6.0);
}
