//! Slice C parser tests: recorded fixtures to typed events, canonical cross-engine
//! comparison, malformed input handling.
//!
//! NOTE on `cursor_agent/ping.ndjson`: it is SYNTHETIC, hand-written to the stream-json
//! shape the vendor documents (cursor-agent is not installed on the research PC). Unlike
//! the claude/codex/opencode fixtures it is not a recording of real engine output.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;

use forge_core::engine::{EngineEvent, EngineKind, EngineSessionId, ResumeToken};
use forge_engines::canonical::{CanonicalEvent, canonical_events};
use forge_engines::parse_claude::ClaudeParser;
use forge_engines::parse_codex::CodexParser;
use forge_engines::parse_cursor_agent::CursorAgentParser;
use forge_engines::parse_opencode::OpencodeParser;
use forge_engines::parser::parser_for;
use forge_engines::stream_parser::StreamParser;

fn fixture(path: &str) -> String {
    let full = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(path);
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("read {}: {e}", full.display()))
}

fn parse_all(parser: &mut dyn StreamParser, ndjson: &str) -> Vec<EngineEvent> {
    let mut events = Vec::new();
    for line in ndjson.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let batch = parser
            .feed_line(line.as_bytes())
            .unwrap_or_else(|e| panic!("fatal parse error on line {line:.80}: {e}"));
        events.extend(batch);
    }
    events.extend(parser.finish().expect("finish"));
    events
}

/// Serializes events to one JSON object per line with volatile values masked:
/// session ids, resume tokens, tool ids and capture timestamps differ per run.
fn normalized(events: &[EngineEvent]) -> String {
    let mut out = String::new();
    for event in events {
        let mut redacted = event.clone();
        match &mut redacted {
            EngineEvent::SessionStarted {
                session_id, resume, ..
            } => {
                *session_id = EngineSessionId::new("<session>");
                if resume.is_some() {
                    *resume = Some(ResumeToken::new("<resume>"));
                }
            }
            EngineEvent::ToolCallStarted { id, .. } | EngineEvent::ToolCallEnded { id, .. } => {
                *id = "<tool>".to_string();
            }
            EngineEvent::PlanUsage { usage } => {
                usage.captured_at_ms = 0;
            }
            _ => {}
        }
        out.push_str(&serde_json::to_string(&redacted).expect("serialize"));
        out.push('\n');
    }
    out
}

fn snapshot_events(name: &str, make_parser: fn() -> Box<dyn StreamParser>, fixtures: &[&str]) {
    let mut combined = String::new();
    for path in fixtures {
        let events = parse_all(make_parser().as_mut(), &fixture(path));
        combined.push_str(&format!("== {path}\n"));
        combined.push_str(&normalized(&events));
    }
    insta::assert_snapshot!(name, combined);
}

#[test]
fn claude_fixture_parses_snapshot() {
    snapshot_events(
        "claude",
        parser_for(EngineKind::Claude).expect("claude parser"),
        &[
            "claude/ping.ndjson",
            "claude/read-tool.ndjson",
            "claude/resume.ndjson",
        ],
    );
}

#[test]
fn codex_fixture_parses_snapshot() {
    snapshot_events(
        "codex",
        parser_for(EngineKind::Codex).expect("codex parser"),
        &[
            "codex/ping.ndjson",
            "codex/read-tool.ndjson",
            "codex/resume.ndjson",
        ],
    );
}

#[test]
fn opencode_fixture_parses_snapshot() {
    snapshot_events(
        "opencode",
        parser_for(EngineKind::Opencode).expect("opencode parser"),
        &[
            "opencode/ping.ndjson",
            "opencode/read-tool.ndjson",
            "opencode/resume.ndjson",
        ],
    );
}

#[test]
fn cursor_agent_fixture_parses_snapshot() {
    snapshot_events(
        "cursor_agent",
        parser_for(EngineKind::CursorAgent).expect("cursor-agent parser"),
        &["cursor_agent/ping.ndjson", "cursor_agent/read-tool.ndjson"],
    );
}

#[test]
fn fixtures_parse_to_same_canonical_sequence() {
    let claude = canonical_events(&parse_all(
        &mut ClaudeParser::new(),
        &fixture("claude/ping.ndjson"),
    ));
    let codex = canonical_events(&parse_all(
        &mut CodexParser::new(),
        &fixture("codex/ping.ndjson"),
    ));
    let opencode = canonical_events(&parse_all(
        &mut OpencodeParser::new(),
        &fixture("opencode/ping.ndjson"),
    ));
    assert_eq!(claude, codex, "claude vs codex canonical ping");
    assert_eq!(codex, opencode, "codex vs opencode canonical ping");
    // cursor-agent has no documented usage event in stream-json, so its canonical
    // sequence is the shared one minus Usage facts. Everything else must match exactly.
    let cursor = canonical_events(&parse_all(
        &mut CursorAgentParser::new(),
        &fixture("cursor_agent/ping.ndjson"),
    ));
    let without_usage: Vec<CanonicalEvent> = claude
        .iter()
        .filter(|e| !matches!(e, CanonicalEvent::Usage))
        .cloned()
        .collect();
    assert_eq!(cursor, without_usage, "cursor canonical ping minus usage");
}

#[test]
fn malformed_json_is_recoverable_error_event_and_stream_continues() {
    let mut parser = ClaudeParser::new();
    let events = parser.feed_line(b"this is not json").expect("recoverable");
    assert_eq!(events.len(), 1);
    match &events[0] {
        EngineEvent::Error {
            kind, recoverable, ..
        } => {
            assert_eq!(*kind, forge_core::engine::EngineErrorKind::StreamMalformed);
            assert!(recoverable);
        }
        other => panic!("expected error event, got {other:?}"),
    }
    // The stream continues: a valid line after the malformed one still parses.
    let valid = r#"{"type":"system","subtype":"init","session_id":"s","model":"m"}"#;
    let events = parser.feed_line(valid.as_bytes()).expect("valid line");
    assert!(matches!(events[0], EngineEvent::SessionStarted { .. }));
}

#[test]
fn invalid_utf8_is_stream_error_event() {
    let mut parser = CodexParser::new();
    let events = parser
        .feed_line(b"{\"type\":\"\xff\xfe\"}")
        .expect("recoverable");
    assert_eq!(events.len(), 1);
    assert!(matches!(
        events[0],
        EngineEvent::Error {
            recoverable: true,
            ..
        }
    ));
}

#[test]
fn missing_required_field_is_fatal_parse_error() {
    let mut parser = ClaudeParser::new();
    // system/init without session_id cannot produce a session start: fatal.
    let result = parser.feed_line(br#"{"type":"system","subtype":"init"}"#);
    assert!(result.is_err(), "expected fatal ParseError, got {result:?}");

    let mut parser = OpencodeParser::new();
    let result = parser.feed_line(br#"{"type":"text","sessionID":"s","part":{"type":"text"}}"#);
    assert!(result.is_err(), "text part without text is fatal");
}

#[test]
fn tool_input_and_output_summaries_are_truncated() {
    let long = "x".repeat(900);
    let input_line = format!(
        r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"t1","name":"Write","input":{{"content":"{long}"}}}}]}}}}"#
    );
    let mut parser = ClaudeParser::new();
    let events = parser.feed_line(input_line.as_bytes()).expect("input line");
    match &events[0] {
        EngineEvent::ToolCallStarted { input_summary, .. } => {
            assert_eq!(input_summary.as_str().chars().count(), 500);
        }
        other => panic!("expected tool start, got {other:?}"),
    }

    let output_line = format!(
        r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t1","content":"{long}"}}]}}}}"#
    );
    let events = parser
        .feed_line(output_line.as_bytes())
        .expect("output line");
    match &events[0] {
        EngineEvent::ToolCallEnded { output_summary, .. } => {
            let summary = output_summary.as_ref().expect("output summary present");
            assert_eq!(summary.as_str().chars().count(), 500);
        }
        other => panic!("expected tool end, got {other:?}"),
    }
}

#[test]
fn usage_is_cumulative_and_cost_is_exact() {
    let events = parse_all(&mut ClaudeParser::new(), &fixture("claude/ping.ndjson"));
    let usage = events
        .iter()
        .find_map(|e| match e {
            EngineEvent::Usage { usage } => Some(*usage),
            _ => None,
        })
        .expect("claude ping has a usage event");
    assert_eq!(usage.input_tokens, Some(3624));
    assert_eq!(usage.output_tokens, Some(44));
    // 0.003844 USD is exactly 3844 microdollars; binary float error must not round down.
    assert_eq!(usage.cost_usd_micros, Some(3844));

    let events = parse_all(&mut CodexParser::new(), &fixture("codex/ping.ndjson"));
    let usage = events
        .iter()
        .find_map(|e| match e {
            EngineEvent::Usage { usage } => Some(*usage),
            _ => None,
        })
        .expect("codex ping has a usage event");
    assert_eq!(usage.input_tokens, Some(16771));
    assert_eq!(usage.cache_read_tokens, Some(10496));
    assert_eq!(usage.cost_usd_micros, None, "codex exec never reports cost");

    // opencode reports usage per step; a tool turn has two steps and the last usage
    // event must be their sum, not the second step alone.
    let events = parse_all(
        &mut OpencodeParser::new(),
        &fixture("opencode/read-tool.ndjson"),
    );
    let last = events
        .iter()
        .rev()
        .find_map(|e| match e {
            EngineEvent::Usage { usage } => Some(*usage),
            _ => None,
        })
        .expect("opencode read-tool has usage events");
    assert_eq!(last.input_tokens, Some(2154 + 167));
    assert_eq!(last.output_tokens, Some(41 + 12));
    assert_eq!(last.cache_read_tokens, Some(10560 + 12672));
    assert_eq!(last.cost_usd_micros, Some(0));
}

#[test]
fn opencode_tool_start_is_emitted_once_per_call() {
    let mut parser = OpencodeParser::new();
    let running = r#"{"type":"tool_use","sessionID":"s","part":{"id":"c1","tool":"read","state":{"status":"running","input":{"path":"a"}}}}"#;
    let done = r#"{"type":"tool_use","sessionID":"s","part":{"id":"c1","tool":"read","state":{"status":"completed","input":{"path":"a"},"output":"x"}}}"#;
    let mut events = parser.feed_line(running.as_bytes()).expect("running");
    events.extend(parser.feed_line(done.as_bytes()).expect("completed"));
    let starts = events
        .iter()
        .filter(|e| matches!(e, EngineEvent::ToolCallStarted { .. }))
        .count();
    let ends = events
        .iter()
        .filter(|e| matches!(e, EngineEvent::ToolCallEnded { .. }))
        .count();
    assert_eq!((starts, ends), (1, 1));
}

#[test]
fn engine_reported_error_result_is_a_process_error() {
    let mut parser = ClaudeParser::new();
    let line = r#"{"type":"result","is_error":true,"result":"boom","usage":{"input_tokens":1,"output_tokens":0}}"#;
    let events = parser.feed_line(line.as_bytes()).expect("result line");
    assert!(events.iter().any(|e| matches!(
        e,
        EngineEvent::Error {
            kind: forge_core::engine::EngineErrorKind::Process,
            recoverable: false,
            ..
        }
    )));
}

#[test]
fn session_resume_token_is_captured() {
    for (make, path) in [
        (
            Box::new(ClaudeParser::new()) as Box<dyn StreamParser>,
            "claude/ping.ndjson",
        ),
        (Box::new(CodexParser::new()), "codex/ping.ndjson"),
        (Box::new(OpencodeParser::new()), "opencode/ping.ndjson"),
    ] {
        let mut parser = make;
        let events = parse_all(parser.as_mut(), &fixture(path));
        match &events[0] {
            EngineEvent::SessionStarted {
                session_id, resume, ..
            } => {
                let token = resume.as_ref().expect("resume token captured");
                assert_eq!(token.as_str(), session_id.as_str());
            }
            other => panic!("{path}: first event is not session start: {other:?}"),
        }
    }
}

#[test]
fn claude_rate_limit_event_becomes_plan_usage() {
    let events = parse_all(&mut ClaudeParser::new(), &fixture("claude/ping.ndjson"));
    let usage = events
        .iter()
        .find_map(|e| match e {
            EngineEvent::PlanUsage { usage } => Some(usage),
            _ => None,
        })
        .expect("claude ping has a plan usage event");
    let five_hour = usage
        .windows
        .iter()
        .find(|w| w.name == "five_hour")
        .expect("five_hour window");
    assert_eq!(five_hour.used_percent, Some(8));
    assert_eq!(five_hour.resets_at_ms, Some(1796266200 * 1000));
    let seven_day = usage
        .windows
        .iter()
        .find(|w| w.name == "seven_day")
        .expect("seven_day window");
    assert_eq!(seven_day.used_percent, Some(1));
}
