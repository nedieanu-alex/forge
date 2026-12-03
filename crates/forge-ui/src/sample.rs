//! Sample data for headless tests and screenshots. It is never loaded by the real app.
//!
//! The sample session is a folded event stream, so screenshots exercise the real
//! transcript rendering. All names and messages are sample data.

use std::path::PathBuf;

use egui::{Color32, CornerRadius, Frame, Margin, RichText, Sense, Stroke, Ui, vec2};
use forge_core::agent::{
    AgentEvent, AgentMode, SessionRow, SessionSettings, SessionStatus, TurnId,
};
use forge_core::engine::{EngineEvent, EngineKind, ToolSummary, TurnEnd};
use forge_core::ipc::EngineInfo;
use forge_core::{Event, EventSeq, Project, ProjectId, Session, SessionId, Topic};

use crate::agent::state::AgentState;
use crate::theme::{Theme, font_regular, font_semibold};

fn session(id: i64, title: &str, status: SessionStatus, checkpoint: Option<u32>) -> SessionRow {
    // Timestamps sit relative to now so the sidebar reads "2h"/"yesterday",
    // like a real project, instead of a fixed epoch drifting into the past.
    let now = forge_core::now_ms().max(0) as u64;
    let age_hours = u64::try_from(id).unwrap_or(0).saturating_mul(5);
    let active_offset = match status {
        SessionStatus::Running => 2 * 60_000,
        SessionStatus::PlanWaiting => 26 * 60_000,
        SessionStatus::Idle => age_hours.saturating_mul(3_600_000),
    };
    SessionRow {
        session: Session {
            id: SessionId(id),
            project: ProjectId(1),
            title: title.to_owned(),
            created_at_ms: now.saturating_sub(3 * 86_400_000 + id as u64) as i64,
        },
        status,
        last_active_ms: now.saturating_sub(active_offset) as i64,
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
    let width = ui.available_width();
    let header_height = 34.0;
    let (header_rect, _) = ui.allocate_exact_size(vec2(width, header_height), Sense::hover());
    ui.painter().hline(
        header_rect.x_range(),
        header_rect.bottom() - 0.5,
        Stroke::new(1.0, c.border),
    );
    let mut header_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(header_rect.shrink2(vec2(12.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    header_ui.spacing_mut().item_spacing.x = 8.0;
    header_ui.label(
        RichText::new("Heads")
            .font(font_semibold(theme.text.dense))
            .color(c.text),
    );
    header_ui.label(
        RichText::new("2 running · 1 waiting")
            .font(font_regular(theme.text.small))
            .color(c.text_muted),
    );
    ui.add_space(10.0);

    head_card(
        ui,
        theme,
        HeadSample {
            name: "Head 1",
            role: "worker",
            engine: "Codex · gpt-5.5 · medium",
            dot: c.ok,
            now: "editing src/lib/posts.ts",
            lines: &[
                (
                    "thinking: getPosts already sorts by date; add offset + limit",
                    c.text_muted,
                ),
                (
                    "\u{2192} index.explore \"getPosts callers\" \u{2192} 3",
                    c.text_2,
                ),
                ("\u{2192} edit src/lib/posts.ts  +31 \u{2212}4", c.text_2),
                (
                    "thinking: page param must clamp to 1..lastPage",
                    c.text_muted,
                ),
                (
                    "\u{2192} edit src/app/blog/page.tsx  +7 \u{2212}2",
                    c.text_2,
                ),
                ("\u{2192} run npm run typecheck", c.text_2),
                ("\u{2713} typecheck passed", c.ok),
            ],
        },
    );
    ui.add_space(10.0);
    head_card(
        ui,
        theme,
        HeadSample {
            name: "Head 2",
            role: "tester",
            engine: "Codex · gpt-5.5 · medium",
            dot: c.warn,
            now: "running tests",
            lines: &[
                (
                    "thinking: Pager needs prev/next + numbered pages",
                    c.text_muted,
                ),
                ("\u{2192} create src/ui/Pager.tsx  +52", c.text_2),
                ("\u{2192} create tests/pager.test.tsx  +12", c.text_2),
                ("\u{2192} run npm test -- pager", c.text_2),
                ("  \u{2713} shows 10 posts on page 1", c.ok),
                ("  \u{2713} reads ?page=2 from the URL", c.ok),
                ("  \u{2026} hides Next on the last page", c.text_muted),
            ],
        },
    );
    ui.add_space(10.0);

    // Waiting verifier: one compact dimmed row, like the canvas.
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        let width = (ui.available_width() - 20.0).max(80.0);
        Frame::new()
            .fill(c.seg_bg)
            .stroke(Stroke::new(1.0, c.border))
            .corner_radius(CornerRadius::same(theme.radii.r9))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(width - 20.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (dot_rect, _) = ui.allocate_exact_size(vec2(7.0, 7.0), Sense::hover());
                    ui.painter()
                        .circle_filled(dot_rect.center(), 3.5, c.dot_idle);
                    ui.label(
                        RichText::new("Verifier")
                            .font(font_semibold(theme.text.dense))
                            .color(c.text_muted),
                    );
                    role_chip(ui, theme, "reviewer");
                    ui.label(
                        RichText::new("Sonnet · starts after merge")
                            .font(font_regular(theme.text.meta))
                            .color(c.text_disabled),
                    );
                });
            });
    });
}

struct HeadSample<'a> {
    name: &'a str,
    role: &'a str,
    engine: &'a str,
    dot: Color32,
    now: &'a str,
    lines: &'a [(&'a str, Color32)],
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

fn small_button(ui: &mut Ui, theme: &Theme, label: &str) {
    let c = theme.colors;
    ui.add(
        egui::Button::new(
            RichText::new(label)
                .font(font_regular(theme.text.small))
                .color(c.text),
        )
        .fill(c.surface_2)
        .stroke(Stroke::new(1.0, c.border_strong))
        .corner_radius(CornerRadius::same(theme.radii.r7))
        .min_size(vec2(0.0, 24.0)),
    );
}

fn head_card(ui: &mut Ui, theme: &Theme, head: HeadSample<'_>) {
    let c = theme.colors;
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        let width = (ui.available_width() - 20.0).max(120.0);
        Frame::new()
            .fill(c.seg_bg)
            .stroke(Stroke::new(1.0, c.border_focus))
            .corner_radius(CornerRadius::same(theme.radii.r9))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width((width - 20.0).max(80.0));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    let (dot_rect, _) = ui.allocate_exact_size(vec2(7.0, 7.0), Sense::hover());
                    ui.painter().circle_filled(dot_rect.center(), 3.5, head.dot);
                    ui.label(
                        RichText::new(head.name)
                            .font(font_semibold(theme.text.dense))
                            .color(c.text),
                    );
                    role_chip(ui, theme, head.role);
                    ui.label(
                        RichText::new(head.engine)
                            .font(font_regular(theme.text.meta))
                            .color(c.text_muted),
                    );
                });
                ui.add_space(2.0);
                ui.label(
                    RichText::new(format!("Now: {}", head.now))
                        .font(font_regular(theme.text.meta))
                        .color(c.text_muted),
                );
                ui.add_space(2.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                for (line, colour) in head.lines {
                    ui.label(
                        RichText::new(*line)
                            .monospace()
                            .size(theme.text.micro)
                            .color(*colour),
                    );
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    small_button(ui, theme, "Interrupt");
                    small_button(ui, theme, "Message");
                    small_button(ui, theme, "Diff");
                });
                ui.add_space(7.0);
            });
    });
}
