//! Focused tests for the M4 Heads UI state and actions.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use forge_core::agent::{SessionRow, SessionSettings, SessionStatus};
use forge_core::engine::{EngineEvent, EngineKind, ToolSummary};
use forge_core::hydra::{
    EngineSpec, HeadDiff, HeadDiffFile, HeadEvent, HeadId, HeadPhase, HeadRow, HeadSlug, RecipeId,
    RoleId,
};
use forge_core::{Event, EventSeq, ProjectId, Session, SessionId, Topic};
use forge_ui::agent::port::{AgentPort, FakePort};
use forge_ui::agent::state::{AgentState, running_count_including_heads};
use forge_ui::composer::pair::{pair_lead_supported, select_pair_recipe};
use forge_ui::heads::diff_view::DiffViewState;
use forge_ui::heads::model::{HeadsModel, head_display_name};
use forge_ui::heads_panel::head_action_call;

fn spec() -> EngineSpec {
    EngineSpec {
        engine: EngineKind::Codex,
        model: None,
        effort: forge_core::agent::EffortLevel::try_from("medium").ok(),
        agent: None,
    }
}

fn row(id: i64, session: i64, phase: HeadPhase) -> HeadRow {
    HeadRow {
        id: HeadId(id),
        lead: SessionId(7),
        session: SessionId(session),
        slug: HeadSlug::try_from(format!("h{id}-worker")).unwrap(),
        role: RoleId::try_from("worker").unwrap(),
        spec: spec(),
        branch: Some(format!("forge/head/7-h{id}-worker")),
        phase,
        now: Some("editing src/lib.rs".to_owned()),
        added: 3,
        removed: 1,
        commits: 1,
        merged: false,
    }
}

fn head_event(seq: u64, event: &HeadEvent) -> Event {
    let new = event.to_new_event(SessionId(7));
    Event {
        seq: EventSeq(seq),
        at_ms: 1_760_000_000_000 + seq as i64,
        topic: new.topic,
        kind: new.kind,
        payload: new.payload,
    }
}

fn engine_event(seq: u64, session: SessionId, event: &EngineEvent) -> Event {
    Event {
        seq: EventSeq(seq),
        at_ms: 1_760_000_000_000 + seq as i64,
        topic: Topic::session(session),
        kind: event.store_kind().to_owned(),
        payload: serde_json::to_value(event).unwrap(),
    }
}

#[test]
fn heads_panel_renders_live_events() {
    let mut model = HeadsModel::default();
    let created = row(1, 21, HeadPhase::Running);
    model.apply_event(&HeadEvent::Created {
        head: created.clone(),
    });
    model.apply_engine_event(
        SessionId(21),
        &EngineEvent::ThinkingDelta {
            text: "page param must clamp".to_owned(),
        },
    );
    model.apply_engine_event(
        SessionId(21),
        &EngineEvent::ToolCallStarted {
            id: "t1".to_owned(),
            name: "edit".to_owned(),
            input_summary: ToolSummary::truncate("src/lib.rs"),
        },
    );
    model.apply_event(&HeadEvent::Stats {
        head: HeadId(1),
        added: 31,
        removed: 4,
        commits: 2,
    });

    let head = model.head(HeadId(1)).expect("head");
    assert_eq!(head.row.phase, HeadPhase::Running);
    assert_eq!((head.row.added, head.row.removed), (31, 4));
    assert_eq!(head_display_name(&head.row), "Head 1");
    assert!(head.lines.text().any(|line| line.contains("thinking:")));
    assert!(
        head.lines
            .text()
            .any(|line| line.contains("edit src/lib.rs"))
    );
}

#[test]
fn interrupt_button_sends_head_interrupt() {
    let action = forge_ui::heads_panel::HeadsAction::Interrupt {
        lead: SessionId(7),
        head: HeadId(2),
    };
    let call = head_action_call(&action).expect("interrupt maps to a head call");
    assert!(matches!(call, forge_core::hydra::HeadCall::Interrupt { head } if head == HeadId(2)));

    let mut port = FakePort::new();
    port.head_call(SessionId(7), call);
    assert_eq!(port.head_calls().len(), 1);
}

#[test]
fn diff_view_shows_head_changes() {
    let diff = HeadDiff {
        head: HeadId(2),
        patch: "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n".to_owned(),
        files: vec![HeadDiffFile {
            path: "src/lib.rs".to_owned(),
            added: 1,
            removed: 1,
        }],
        truncated: false,
    };
    let view = DiffViewState::new(diff);
    assert_eq!(view.files()[0].path, "src/lib.rs");
    assert!(view.patch().contains("+new"));
    assert!(!view.truncated());
}

#[test]
fn pair_chip_persists_recipe_and_cursor_cannot_lead() {
    let recipe = RecipeId::try_from("opus-codex").unwrap();
    let mut settings = SessionSettings::default();
    select_pair_recipe(&mut settings, Some(recipe.clone()));
    assert_eq!(settings.pair, Some(recipe));
    select_pair_recipe(&mut settings, None);
    assert_eq!(settings.pair, None);
    assert!(!pair_lead_supported(EngineKind::CursorAgent));
    assert!(pair_lead_supported(EngineKind::Claude));
}

#[test]
fn status_slot_counts_heads() {
    let mut state = AgentState::default();
    let lead = SessionId(7);
    state.selected = Some(lead);
    let mut model = HeadsModel::default();
    model.apply_event(&HeadEvent::Created {
        head: row(1, 21, HeadPhase::Running),
    });
    state.heads.insert(lead, model);
    assert_eq!(running_count_including_heads(&state), 1);
    let text = forge_ui::agent::state::hydra_status_text(false, state.heads.get(&lead).unwrap())
        .expect("hydra status");
    assert!(text.contains("Lead waiting"));
    assert!(text.contains("Head 1 building"));
}

#[test]
fn heads_survive_reconnect_without_duplicates() {
    let mut state = AgentState::default();
    let event = head_event(
        10,
        &HeadEvent::Created {
            head: row(1, 21, HeadPhase::Running),
        },
    );
    state.apply(&forge_ui::agent::port::PortEvent::Daemon(event.clone()));
    state.apply(&forge_ui::agent::port::PortEvent::Daemon(event));
    let model = state.heads.get(&SessionId(7)).expect("heads model");
    assert_eq!(model.rows().count(), 1);

    let stream = engine_event(
        11,
        SessionId(21),
        &EngineEvent::ThinkingDelta {
            text: "once".to_owned(),
        },
    );
    state.apply(&forge_ui::agent::port::PortEvent::Daemon(stream.clone()));
    state.apply(&forge_ui::agent::port::PortEvent::Daemon(stream));
    let head = model_rows_head(&state, HeadId(1));
    assert_eq!(
        head.lines
            .text()
            .filter(|line| line.contains("once"))
            .count(),
        1
    );
}

fn model_rows_head(state: &AgentState, id: HeadId) -> &forge_ui::heads::model::HeadUi {
    state
        .heads
        .get(&SessionId(7))
        .and_then(|model| model.head(id))
        .expect("head")
}

#[test]
fn agent_state_session_fixture_compiles() {
    let now = forge_core::now_ms();
    let row = SessionRow {
        session: Session {
            id: SessionId(7),
            project: ProjectId(1),
            title: "lead".to_owned(),
            created_at_ms: now,
        },
        status: SessionStatus::Running,
        last_active_ms: now,
        checkpoint: None,
        settings: SessionSettings::default(),
    };
    assert_eq!(row.session.id, SessionId(7));
}
