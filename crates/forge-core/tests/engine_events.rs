//! Slice A tests for the engine event contract: JSON shape, truncation and the
//! `EngineEvent` to `NewEvent` store mapping.

use forge_core::engine::{
    EngineErrorKind, EngineEvent, EngineKind, EngineSessionId, ResumeToken, TimeoutKind,
    ToolSummary, TurnEnd,
};
use forge_core::{SessionId, Topic};

fn sample_event() -> EngineEvent {
    EngineEvent::SessionStarted {
        engine: EngineKind::Claude,
        session_id: EngineSessionId::new("sess-1"),
        resume: Some(ResumeToken::new("tok-1")),
        model: Some("opus".to_string()),
    }
}

#[test]
fn engine_event_json_snapshot() {
    let events = vec![
        sample_event(),
        EngineEvent::TextDelta {
            text: "po".to_string(),
        },
        EngineEvent::TextFinal {
            text: "pong".to_string(),
        },
        EngineEvent::ThinkingDelta {
            text: "hmm".to_string(),
        },
        EngineEvent::ThinkingFinal {
            text: "hmm".to_string(),
        },
        EngineEvent::ToolCallStarted {
            id: "tool-1".to_string(),
            name: "Read".to_string(),
            input_summary: ToolSummary::truncate("{\"file_path\":\"a.rs\"}"),
        },
        EngineEvent::ToolCallEnded {
            id: "tool-1".to_string(),
            is_error: false,
            output_summary: Some(ToolSummary::truncate("fn main() {}")),
        },
        EngineEvent::Usage {
            usage: forge_core::engine::TokenUsage {
                input_tokens: Some(10),
                output_tokens: Some(4),
                cache_read_tokens: Some(2),
                cache_write_tokens: Some(1),
                cost_usd_micros: Some(3844),
            },
        },
        EngineEvent::Error {
            kind: EngineErrorKind::StreamMalformed,
            message: "bad line".to_string(),
            recoverable: true,
        },
        EngineEvent::Exited {
            outcome: TurnEnd::Completed { exit_code: Some(0) },
        },
    ];
    insta::assert_json_snapshot!(events);
}

#[test]
fn turn_end_json_snapshot() {
    let ends = vec![
        TurnEnd::Completed { exit_code: Some(0) },
        TurnEnd::Completed { exit_code: None },
        TurnEnd::Interrupted,
        TurnEnd::TimedOut {
            kind: TimeoutKind::Idle,
        },
        TurnEnd::TimedOut {
            kind: TimeoutKind::Ceiling,
        },
        TurnEnd::Failed {
            kind: EngineErrorKind::Spawn,
        },
    ];
    insta::assert_json_snapshot!(ends);
}

#[test]
fn tool_summary_truncates_at_500_chars_without_splitting_unicode() {
    let ascii = "a".repeat(600);
    let summary = ToolSummary::truncate(&ascii);
    assert_eq!(summary.as_str().chars().count(), 500);

    // A 4-byte scalar (U+1F600) at the boundary must never be split.
    let mut wide = "x".repeat(499);
    wide.push('\u{1F600}');
    wide.push_str("tail");
    let summary = ToolSummary::truncate(&wide);
    assert_eq!(summary.as_str().chars().count(), 500);
    assert!(summary.as_str().ends_with('\u{1F600}'));

    let short = ToolSummary::truncate("hi");
    assert_eq!(short.as_str(), "hi");
}

#[test]
fn engine_event_to_store_event_uses_session_topic_and_engine_kind() {
    let event = sample_event();
    let new = event.to_new_event(SessionId(7));
    assert_eq!(new.topic, Topic::session(SessionId(7)));
    assert_eq!(new.kind, "engine.session_started");
    let payload = serde_json::to_value(&event).unwrap_or_default();
    assert_eq!(new.payload, payload);
    assert_eq!(new.payload["t"], "session_started");

    let exited = EngineEvent::Exited {
        outcome: TurnEnd::Interrupted,
    };
    let new = exited.to_new_event(SessionId(2));
    assert_eq!(new.kind, "engine.exited");
    assert_eq!(new.topic, Topic::session(SessionId(2)));
}
