//! Engine domain types: the stable event schema every backend produces and the store,
//! IPC and UI consume. Process and HTTP machinery lives in `forge-engines`; these types
//! are the boundary.

use serde::{Deserialize, Serialize};

use crate::{NewEvent, SessionId, Topic, UnixMs};

/// Which engine a turn runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    /// Claude Code CLI.
    Claude,
    /// OpenAI Codex CLI.
    Codex,
    /// Cursor `cursor-agent` CLI.
    CursorAgent,
    /// OpenCode CLI.
    Opencode,
    /// Anthropic API backend.
    AnthropicApi,
    /// OpenAI API backend.
    OpenAiApi,
    /// Local Ollama backend.
    Ollama,
}

/// What an engine backend can report or do. CLI capabilities come from the registry;
/// API backends set their own honestly (no resume without conversation reconstruction,
/// no invented cost).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// Streams assistant text incrementally.
    pub streaming_text: bool,
    /// Emits thinking text.
    pub thinking: bool,
    /// Reports tool call start and end.
    pub tool_calls: bool,
    /// Reports token usage.
    pub usage: bool,
    /// Reports exact cost in microdollars.
    pub exact_cost: bool,
    /// Can resume an earlier session.
    pub resume: bool,
    /// Exposes plan/quota usage anywhere (stream or reader).
    pub plan_usage: bool,
    /// Accepts an explicit effort level.
    pub effort: bool,
}

/// An engine's own session id, opaque to Forge. Distinct from a Forge [`SessionId`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EngineSessionId(String);

impl EngineSessionId {
    /// Wrap an engine-reported session id.
    pub fn new(id: impl Into<String>) -> Self {
        EngineSessionId(id.into())
    }

    /// The id text as the engine reported it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Opaque state needed to resume an engine session.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ResumeToken(String);

impl ResumeToken {
    /// Wrap a resume token.
    pub fn new(token: impl Into<String>) -> Self {
        ResumeToken(token.into())
    }

    /// The token text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A bounded summary of tool input or output. Never the full payload, so secrets and
/// large files stay out of the event log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ToolSummary(String);

impl ToolSummary {
    /// Maximum length in Unicode scalar values.
    pub const MAX_CHARS: usize = 500;

    /// Truncate `input` to at most [`ToolSummary::MAX_CHARS`] scalars without splitting one.
    pub fn truncate(input: &str) -> Self {
        ToolSummary(input.chars().take(Self::MAX_CHARS).collect())
    }

    /// The summary text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One fact in an engine turn. Serde-tagged with snake_case variant names; a store event
/// uses kind `engine.<variant>` and the serialized event as payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum EngineEvent {
    /// The engine reported its session id.
    SessionStarted {
        /// Which engine runs the turn.
        engine: EngineKind,
        /// The engine's session id.
        session_id: EngineSessionId,
        /// Resume state to reuse for a later turn, when the engine exposes it.
        resume: Option<ResumeToken>,
        /// The model in use, when reported.
        model: Option<String>,
    },
    /// A chunk of assistant text.
    TextDelta {
        /// The chunk.
        text: String,
    },
    /// The complete assistant text for one message; replaces the assembled deltas.
    TextFinal {
        /// The full message text.
        text: String,
    },
    /// A chunk of thinking text.
    ThinkingDelta {
        /// The chunk.
        text: String,
    },
    /// The complete thinking text for one message.
    ThinkingFinal {
        /// The full thinking text.
        text: String,
    },
    /// A tool call started.
    ToolCallStarted {
        /// The engine's tool call id.
        id: String,
        /// The tool name.
        name: String,
        /// Bounded summary of the input.
        input_summary: ToolSummary,
    },
    /// A tool call ended.
    ToolCallEnded {
        /// The engine's tool call id.
        id: String,
        /// Whether the tool reported an error.
        is_error: bool,
        /// Bounded summary of the output, when there is one.
        output_summary: Option<ToolSummary>,
    },
    /// Cumulative token usage within the turn.
    Usage {
        /// The cumulative counters.
        usage: TokenUsage,
    },
    /// Plan or quota usage reported by the engine.
    PlanUsage {
        /// The plan usage snapshot.
        usage: PlanUsage,
    },
    /// Something went wrong. Recoverable errors let the stream continue.
    Error {
        /// What kind of failure.
        kind: EngineErrorKind,
        /// Human-readable detail, sanitized.
        message: String,
        /// Whether the turn can continue.
        recoverable: bool,
    },
    /// Terminal event. Exactly one per started turn.
    Exited {
        /// How the turn ended.
        outcome: TurnEnd,
    },
}

impl EngineEvent {
    /// The store event kind for this event, `engine.<variant>`.
    pub fn store_kind(&self) -> &'static str {
        match self {
            EngineEvent::SessionStarted { .. } => "engine.session_started",
            EngineEvent::TextDelta { .. } => "engine.text_delta",
            EngineEvent::TextFinal { .. } => "engine.text_final",
            EngineEvent::ThinkingDelta { .. } => "engine.thinking_delta",
            EngineEvent::ThinkingFinal { .. } => "engine.thinking_final",
            EngineEvent::ToolCallStarted { .. } => "engine.tool_call_started",
            EngineEvent::ToolCallEnded { .. } => "engine.tool_call_ended",
            EngineEvent::Usage { .. } => "engine.usage",
            EngineEvent::PlanUsage { .. } => "engine.plan_usage",
            EngineEvent::Error { .. } => "engine.error",
            EngineEvent::Exited { .. } => "engine.exited",
        }
    }

    /// Map this event to a store [`NewEvent`] under the session's topic.
    pub fn to_new_event(&self, session: SessionId) -> NewEvent {
        NewEvent {
            topic: Topic::session(session),
            kind: self.store_kind().to_string(),
            payload: serde_json::to_value(self).unwrap_or(serde_json::Value::Null),
        }
    }
}

/// Cumulative token usage. Fields are optional only because a source may omit them.
/// Cost is integer microdollars; no backend estimates a cost it does not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TokenUsage {
    /// Input tokens so far.
    pub input_tokens: Option<u64>,
    /// Output tokens so far.
    pub output_tokens: Option<u64>,
    /// Cache-read tokens so far.
    pub cache_read_tokens: Option<u64>,
    /// Cache-write tokens so far.
    pub cache_write_tokens: Option<u64>,
    /// Exact cost in microdollars, when the source reports one.
    pub cost_usd_micros: Option<u64>,
}

/// A plan/quota snapshot for one engine account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanUsage {
    /// Which engine account this describes.
    pub engine: EngineKind,
    /// When the snapshot was captured.
    pub captured_at_ms: UnixMs,
    /// One entry per quota window the engine exposes.
    pub windows: Vec<PlanWindow>,
}

/// One quota window (for example five-hour or seven-day).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanWindow {
    /// Window name as the engine calls it.
    pub name: String,
    /// Percentage used, 0-100.
    pub used_percent: Option<u8>,
    /// Units used, when the engine counts units.
    pub used_units: Option<u64>,
    /// Unit limit, when known.
    pub limit_units: Option<u64>,
    /// What the units are (tokens, requests, ...).
    pub unit: Option<String>,
    /// When the window resets.
    pub resets_at_ms: Option<UnixMs>,
}

/// Which timeout ended a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeoutKind {
    /// No output bytes for the idle duration.
    Idle,
    /// Total wall time hit the ceiling.
    Ceiling,
}

/// What kind of failure an error event or failed turn describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineErrorKind {
    /// The process could not be spawned.
    Spawn,
    /// Pipe or stream I/O failed.
    Io,
    /// The output stream was not the documented format.
    StreamMalformed,
    /// The output stream exceeded a size limit.
    StreamTooLarge,
    /// The process itself failed.
    Process,
    /// A timeout fired.
    Timeout,
    /// The turn was interrupted.
    Interrupted,
    /// Authentication failed.
    Auth,
    /// The engine rate-limited the request.
    RateLimited,
    /// The backend is not reachable or not installed.
    BackendUnavailable,
    /// The engine does not support the requested operation.
    Unsupported,
    /// A Forge-internal failure.
    Internal,
}

/// How a turn ended. `Completed` means the engine ended by itself, including with a
/// nonzero exit code. `Failed` means Forge could not complete the exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "end", rename_all = "snake_case")]
pub enum TurnEnd {
    /// The engine or HTTP exchange ended by itself.
    Completed {
        /// Process exit code, when there is a process and it reported one.
        exit_code: Option<i32>,
    },
    /// The user or caller interrupted the turn.
    Interrupted,
    /// A timeout fired.
    TimedOut {
        /// Which timeout.
        kind: TimeoutKind,
    },
    /// Forge could not complete the exchange.
    Failed {
        /// What kind of failure.
        kind: EngineErrorKind,
    },
}
