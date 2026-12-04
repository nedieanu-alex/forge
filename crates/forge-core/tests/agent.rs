//! Agentic contract tests: wire JSON shape and validated model/effort ids.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use forge_core::agent::{
    AgentEvent, AgentMode, EffortLevel, InvalidId, ModelId, SessionSettings, SessionStatus,
    StartTurn, TurnId,
};
use forge_core::engine::{EngineErrorKind, EngineKind, TokenUsage, TurnEnd};
use forge_core::{ProjectId, Session, SessionId, Topic};

fn model(text: &str) -> ModelId {
    ModelId::try_from(text).expect("valid model")
}

fn effort(text: &str) -> EffortLevel {
    EffortLevel::try_from(text).expect("valid effort")
}

fn session_row() -> forge_core::agent::SessionRow {
    forge_core::agent::SessionRow {
        session: Session {
            id: SessionId(7),
            project: ProjectId(1),
            title: "fix the failing test".to_string(),
            created_at_ms: 100,
        },
        status: SessionStatus::Running,
        last_active_ms: 200,
        checkpoint: Some(2),
        settings: SessionSettings {
            engine: EngineKind::Claude,
            model: Some(model("sonnet")),
            effort: Some(effort("high")),
            mode: AgentMode::Build,
            ask_model: Some(model("haiku")),
            idle_timeout_s: Some(600),
            pair: None,
            acp: None,
        },
    }
}

fn start_turn() -> StartTurn {
    StartTurn {
        session: SessionId(7),
        prompt: "fix the failing test".to_string(),
        mode: AgentMode::Build,
        engine: EngineKind::Claude,
        model: Some(model("sonnet")),
        effort: Some(effort("high")),
        attachments: vec!["src/main.rs".into()],
        approves_plan: None,
        acp: None,
    }
}

#[test]
fn agent_wire_json_snapshot() {
    let start = start_turn();
    let events = vec![
        AgentEvent::TurnStarted {
            turn: TurnId(3),
            n: 2,
            mode: AgentMode::Build,
            engine: EngineKind::Claude,
            model: Some(model("sonnet")),
            effort: Some(effort("high")),
            prompt: "fix the failing test".to_string(),
            attachments: vec!["src/main.rs".into()],
            approves_plan: Some(1),
            agent: None,
        },
        AgentEvent::TurnEnded {
            turn: TurnId(3),
            end: TurnEnd::Failed {
                kind: EngineErrorKind::Interrupted,
            },
            usage: TokenUsage {
                input_tokens: Some(1200),
                output_tokens: Some(340),
                cache_read_tokens: None,
                cache_write_tokens: None,
                cost_usd_micros: Some(3100),
            },
        },
        AgentEvent::CheckpointCreated {
            n: 2,
            tracked: true,
        },
        AgentEvent::SessionRewound { to: 1, restored: 4 },
        AgentEvent::SessionUpdated(session_row()),
    ];
    for event in &events {
        let value = serde_json::to_value(event).expect("serialize event");
        let round_tripped: AgentEvent = serde_json::from_value(value).expect("deserialize event");
        assert_eq!(&round_tripped, event);
    }
    insta::assert_json_snapshot!(serde_json::json!({
        "start_turn": start,
        "events": events,
    }));
}

#[test]
fn model_id_rejects_leading_dash_and_controls() {
    assert_eq!(
        ModelId::try_from("-opus".to_string()).expect_err("dash"),
        InvalidId::LeadingDash
    );
    assert_eq!(
        ModelId::try_from("bad\nmodel".to_string()).expect_err("control"),
        InvalidId::ControlCharacter
    );
    assert_eq!(
        ModelId::try_from(String::new()).expect_err("empty"),
        InvalidId::Empty
    );
    assert_eq!(
        ModelId::try_from("x".repeat(129)).expect_err("too long"),
        InvalidId::TooLong
    );
    assert_eq!(
        ModelId::try_from("x".repeat(128))
            .expect("128 chars")
            .as_str()
            .chars()
            .count(),
        128
    );
    assert_eq!(
        model("claude-haiku-4-5-20251001").as_str(),
        "claude-haiku-4-5-20251001"
    );
    assert_eq!(
        EffortLevel::try_from("-high").expect_err("dash effort"),
        InvalidId::LeadingDash
    );
    assert_eq!(
        EffortLevel::try_from("bad\0effort").expect_err("control effort"),
        InvalidId::ControlCharacter
    );
}

#[test]
fn agent_event_maps_to_session_store_event() {
    let event = AgentEvent::CheckpointCreated {
        n: 2,
        tracked: true,
    };
    let stored = event.to_new_event(SessionId(7));
    assert_eq!(stored.topic, Topic::session(SessionId(7)));
    assert_eq!(stored.kind, "checkpoint.created");
    assert_eq!(stored.payload["t"], "checkpoint_created");

    let updated = AgentEvent::SessionUpdated(session_row()).to_new_event(SessionId(999));
    assert_eq!(updated.topic, Topic::project(ProjectId(1)));
    assert_eq!(updated.kind, "session.updated");
}

#[test]
fn effective_engine_spec_follows_pair_lead_or_session() {
    let mut settings = session_row().settings;
    let own = settings.effective_engine_spec();
    assert_eq!(own.engine, EngineKind::Claude);
    assert_eq!(own.model.as_ref().map(ModelId::as_str), Some("sonnet"));
    assert_eq!(own.effort.as_ref().map(EffortLevel::as_str), Some("high"));

    settings.engine = EngineKind::Codex;
    settings.pair = Some(forge_core::hydra::RecipeId::try_from("opus-codex").unwrap());
    let lead = settings.effective_engine_spec();
    let recipe = forge_core::hydra::builtin_recipe(settings.pair.as_ref().unwrap()).unwrap();
    assert_eq!(lead, recipe.lead);
    assert_eq!(lead.engine, EngineKind::Claude);

    settings.pair = Some(forge_core::hydra::RecipeId::try_from("not-a-recipe").unwrap());
    let fallback = settings.effective_engine_spec();
    assert_eq!(fallback.engine, EngineKind::Codex);
}
