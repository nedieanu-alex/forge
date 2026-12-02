//! Parser for `cursor-agent -p --output-format stream-json` stdout.
//!
//! UNVERIFIED: cursor-agent is not installed on the research PC. The shape below follows
//! the vendor docs (cursor.com/docs/cli/headless, cursor.com/docs/cli/reference/parameters)
//! and third-party write-ups of the stream-json format: `system`/`init` carries the
//! session id, `assistant` carries content blocks filtered to `type: "text"`, `tool_call`
//! has `started`/`completed` subtypes with a typed inner object, and `result` ends the
//! turn with `success` or `error`. The test fixture is synthetic, built to this shape.

use forge_core::engine::{
    EngineErrorKind, EngineEvent, EngineKind, EngineSessionId, ResumeToken, ToolSummary,
};
use serde_json::Value;

use crate::stream_parser::{ParseError, StreamParser};

/// Parser for one cursor-agent NDJSON stream. Every line is self-describing, so it keeps
/// no state between lines.
#[derive(Debug, Default)]
pub struct CursorAgentParser;

impl CursorAgentParser {
    /// A fresh parser at the start of a stream.
    pub fn new() -> Self {
        Self
    }
}

fn fatal(message: impl Into<String>) -> ParseError {
    ParseError::new(format!("cursor-agent: {}", message.into()))
}

fn required_str<'v>(v: &'v Value, key: &str) -> Result<&'v str, ParseError> {
    v.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| fatal(format!("missing or non-string field `{key}`")))
}

impl StreamParser for CursorAgentParser {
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
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
        let subtype = v.get("subtype").and_then(Value::as_str).unwrap_or("");
        let mut out = Vec::new();
        match ty {
            "system" => {
                if subtype == "init" {
                    let session_id = required_str(&v, "session_id")?;
                    out.push(EngineEvent::SessionStarted {
                        engine: EngineKind::CursorAgent,
                        session_id: EngineSessionId::new(session_id),
                        resume: Some(ResumeToken::new(session_id)),
                        model: v.get("model").and_then(Value::as_str).map(str::to_string),
                    });
                } else {
                    tracing::debug!(subtype, "ignoring cursor-agent system event");
                }
            }
            "assistant" => {
                let message = v
                    .get("message")
                    .ok_or_else(|| fatal("assistant event missing message object"))?;
                if let Some(content) = message.get("content").and_then(Value::as_array) {
                    let text: String = content
                        .iter()
                        .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                        .filter_map(|b| b.get("text").and_then(Value::as_str))
                        .collect();
                    if !text.is_empty() {
                        out.push(EngineEvent::TextFinal { text });
                    }
                }
            }
            "tool_call" => {
                let inner = v
                    .get("tool_call")
                    .ok_or_else(|| fatal("tool_call event missing tool_call object"))?;
                // The inner object is typed per tool, e.g. `{"shellToolCall": {"args": ...}}`;
                // the single key is the tool name.
                let (name, body) = inner
                    .as_object()
                    .and_then(|obj| obj.iter().next())
                    .map(|(k, body)| (k.clone(), body.clone()))
                    .ok_or_else(|| fatal("tool_call object has no typed entry"))?;
                let id = v
                    .get("call_id")
                    .and_then(Value::as_str)
                    .or_else(|| body.get("id").and_then(Value::as_str))
                    .unwrap_or("tool")
                    .to_string();
                match subtype {
                    "started" => {
                        let input = body.get("args").map(|a| a.to_string()).unwrap_or_default();
                        out.push(EngineEvent::ToolCallStarted {
                            id,
                            name,
                            input_summary: ToolSummary::truncate(&input),
                        });
                    }
                    "completed" => {
                        let result = body
                            .get("result")
                            .map(|r| match r {
                                Value::String(s) => s.clone(),
                                other => other.to_string(),
                            })
                            .unwrap_or_default();
                        out.push(EngineEvent::ToolCallEnded {
                            id,
                            is_error: body
                                .get("is_error")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            output_summary: Some(ToolSummary::truncate(&result)),
                        });
                    }
                    other => {
                        tracing::debug!(other, "ignoring cursor-agent tool_call subtype");
                    }
                }
            }
            "result" => {
                if subtype == "error" {
                    let message = v
                        .get("result")
                        .and_then(Value::as_str)
                        .unwrap_or("cursor-agent result error")
                        .to_string();
                    out.push(EngineEvent::Error {
                        kind: EngineErrorKind::Process,
                        message,
                        recoverable: false,
                    });
                }
                // A success result carries the same text already seen in assistant
                // events; nothing new to emit. No usage is documented for the format.
            }
            other => {
                tracing::debug!(other, "ignoring unknown cursor-agent event type");
            }
        }
        Ok(out)
    }

    fn finish(&mut self) -> Result<Vec<EngineEvent>, ParseError> {
        Ok(Vec::new())
    }
}
