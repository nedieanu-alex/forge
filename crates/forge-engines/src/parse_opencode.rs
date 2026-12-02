//! Parser for `opencode run --format json` stdout.
//!
//! Shape, measured in `tests/fixtures/opencode/*.ndjson`:
//! - every line carries `sessionID` (the `--session` resume token); the first line seen
//!   becomes the session start.
//! - `text` events carry a complete text part; emitted as deltas because several parts
//!   make up one answer (canonical comparison coalesces them).
//! - `tool_use` events carry `.part.state` with `status`/`input`/`output`; a `completed`
//!   state in a single event yields start and end together.
//! - `step_finish` carries the `tokens` and float-dollar `cost` of that one step; a turn
//!   with tool calls has several steps, so the parser sums them into cumulative usage.

use std::collections::HashSet;

use forge_core::engine::{
    EngineErrorKind, EngineEvent, EngineKind, EngineSessionId, ResumeToken, TokenUsage, ToolSummary,
};
use serde_json::Value;

use crate::stream_parser::{ParseError, StreamParser};

/// Stateful parser for one opencode NDJSON stream.
#[derive(Debug, Default)]
pub struct OpencodeParser {
    session_started: bool,
    /// Tool call ids whose start was already emitted.
    started_tools: HashSet<String>,
    /// Usage summed over the steps seen so far.
    total: TokenUsage,
}

impl OpencodeParser {
    /// A fresh parser at the start of a stream.
    pub fn new() -> Self {
        Self::default()
    }
}

/// Adds one step's counter to the running total. A counter stays `None` only while no
/// step has reported it.
fn add(total: &mut Option<u64>, step: Option<u64>) {
    if let Some(n) = step {
        *total = Some(total.unwrap_or(0).saturating_add(n));
    }
}

fn fatal(message: impl Into<String>) -> ParseError {
    ParseError::new(format!("opencode: {}", message.into()))
}

fn required_str<'v>(v: &'v Value, key: &str) -> Result<&'v str, ParseError> {
    v.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| fatal(format!("missing or non-string field `{key}`")))
}

impl StreamParser for OpencodeParser {
    fn feed_line(&mut self, line: &[u8]) -> Result<Vec<EngineEvent>, ParseError> {
        let text = match std::str::from_utf8(line) {
            Ok(t) => t,
            Err(e) => {
                return Ok(vec![EngineEvent::Error {
                    kind: EngineErrorKind::StreamMalformed,
                    message: format!("invalid UTF-8 in stream: {e}"),
                    recoverable: true,
                }]);
            }
        };
        let v: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(e) => {
                return Ok(vec![EngineEvent::Error {
                    kind: EngineErrorKind::StreamMalformed,
                    message: format!("malformed JSON line: {e}"),
                    recoverable: true,
                }]);
            }
        };
        let mut out = Vec::new();
        if !self.session_started
            && let Some(session) = v.get("sessionID").and_then(Value::as_str)
        {
            self.session_started = true;
            out.push(EngineEvent::SessionStarted {
                engine: EngineKind::Opencode,
                session_id: EngineSessionId::new(session),
                resume: Some(ResumeToken::new(session)),
                model: None,
            });
        }
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
        match ty {
            "step_start" => {}
            "text" => {
                let part = v
                    .get("part")
                    .ok_or_else(|| fatal("text event missing part object"))?;
                let t = required_str(part, "text")?;
                if !t.is_empty() {
                    out.push(EngineEvent::TextDelta {
                        text: t.to_string(),
                    });
                }
            }
            "tool_use" => {
                let part = v
                    .get("part")
                    .ok_or_else(|| fatal("tool_use event missing part object"))?;
                let id = required_str(part, "id")?.to_string();
                let name = required_str(part, "tool")?.to_string();
                let state = part
                    .get("state")
                    .ok_or_else(|| fatal("tool_use part missing state object"))?;
                let status = state.get("status").and_then(Value::as_str).unwrap_or("");
                let input_text = state
                    .get("input")
                    .map(|i| i.to_string())
                    .unwrap_or_default();
                // A start is emitted once per call id, whether the first state seen is
                // pending, running or already completed.
                let mut push_start = |out: &mut Vec<EngineEvent>| {
                    if self.started_tools.insert(id.clone()) {
                        out.push(EngineEvent::ToolCallStarted {
                            id: id.clone(),
                            name: name.clone(),
                            input_summary: ToolSummary::truncate(&input_text),
                        });
                    }
                };
                match status {
                    "completed" | "error" => {
                        let output = state
                            .get("output")
                            .and_then(Value::as_str)
                            .or_else(|| state.get("error").and_then(Value::as_str))
                            .unwrap_or("");
                        push_start(&mut out);
                        out.push(EngineEvent::ToolCallEnded {
                            id,
                            is_error: status == "error",
                            output_summary: Some(ToolSummary::truncate(output)),
                        });
                    }
                    "running" | "pending" => {
                        push_start(&mut out);
                    }
                    other => {
                        tracing::debug!(other, "ignoring opencode tool state");
                    }
                }
            }
            "step_finish" => {
                let part = v
                    .get("part")
                    .ok_or_else(|| fatal("step_finish event missing part object"))?;
                let tokens = part
                    .get("tokens")
                    .ok_or_else(|| fatal("step_finish part missing tokens object"))?;
                let cache = tokens.get("cache").cloned().unwrap_or(Value::Null);
                // Float dollars to integer microdollars; rounding absorbs binary
                // representation error. Negative or non-finite costs are not a cost.
                let cost = part
                    .get("cost")
                    .and_then(Value::as_f64)
                    .filter(|usd| usd.is_finite() && *usd >= 0.0)
                    .map(|usd| (usd * 1_000_000.0).round() as u64);
                let total = &mut self.total;
                add(
                    &mut total.input_tokens,
                    tokens.get("input").and_then(Value::as_u64),
                );
                add(
                    &mut total.output_tokens,
                    tokens.get("output").and_then(Value::as_u64),
                );
                add(
                    &mut total.cache_read_tokens,
                    cache.get("read").and_then(Value::as_u64),
                );
                add(
                    &mut total.cache_write_tokens,
                    cache.get("write").and_then(Value::as_u64),
                );
                add(&mut total.cost_usd_micros, cost);
                out.push(EngineEvent::Usage { usage: self.total });
            }
            other => {
                tracing::debug!(other, "ignoring unknown opencode event type");
            }
        }
        Ok(out)
    }

    fn finish(&mut self) -> Result<Vec<EngineEvent>, ParseError> {
        Ok(Vec::new())
    }
}
