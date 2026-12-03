//! Agentic-mode domain types: composer modes, turns, session rows and the events
//! the daemon publishes for them. These types are the IPC boundary, so model and
//! effort strings are validated before they can exist.

use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::engine::{EngineKind, ResumeToken, TokenUsage, TurnEnd};
use crate::hydra::{EngineSpec, RecipeId, builtin_recipe};
use crate::{NewEvent, Session, SessionId, Topic, UnixMs};

/// The composer mode chosen by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentMode {
    /// The agent may edit files and run commands inside the engine's workspace posture.
    Build,
    /// The agent proposes a plan without changing files.
    Plan,
    /// The agent answers a question without changing files.
    Ask,
}

/// Id of a turn (a row id in the store).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TurnId(pub i64);

/// Why a model or effort string is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidId {
    /// The value is empty.
    #[error("value is empty")]
    Empty,
    /// The value is longer than 128 Unicode scalar values.
    #[error("value is longer than 128 characters")]
    TooLong,
    /// The value starts with `-`, which could become an option downstream.
    #[error("value must not start with '-'")]
    LeadingDash,
    /// The value contains a control character.
    #[error("value contains a control character")]
    ControlCharacter,
}

fn validate_id(value: &str) -> Result<(), InvalidId> {
    if value.is_empty() {
        return Err(InvalidId::Empty);
    }
    if value.chars().count() > 128 {
        return Err(InvalidId::TooLong);
    }
    if value.starts_with('-') {
        return Err(InvalidId::LeadingDash);
    }
    if value.chars().any(char::is_control) {
        return Err(InvalidId::ControlCharacter);
    }
    Ok(())
}

/// A validated engine model name or alias. It is non-empty, at most 128 Unicode
/// scalar values, never starts with `-` and contains no control characters.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct ModelId(String);

impl ModelId {
    /// The model text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consume the id and return its text.
    pub fn into_string(self) -> String {
        self.0
    }
}

impl TryFrom<String> for ModelId {
    type Error = InvalidId;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        validate_id(&value)?;
        Ok(ModelId(value))
    }
}

impl TryFrom<&str> for ModelId {
    type Error = InvalidId;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::try_from(value.to_owned())
    }
}

impl FromStr for ModelId {
    type Err = InvalidId;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_from(value)
    }
}

impl<'de> Deserialize<'de> for ModelId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::try_from(value).map_err(serde::de::Error::custom)
    }
}

/// A validated free-form effort level. Engines disagree about which levels exist,
/// so the value is constrained for argv safety rather than constrained to one list.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct EffortLevel(String);

impl EffortLevel {
    /// The effort text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consume the level and return its text.
    pub fn into_string(self) -> String {
        self.0
    }
}

impl TryFrom<String> for EffortLevel {
    type Error = InvalidId;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        validate_id(&value)?;
        Ok(EffortLevel(value))
    }
}

impl TryFrom<&str> for EffortLevel {
    type Error = InvalidId;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::try_from(value.to_owned())
    }
}

impl FromStr for EffortLevel {
    type Err = InvalidId;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_from(value)
    }
}

impl<'de> Deserialize<'de> for EffortLevel {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::try_from(value).map_err(serde::de::Error::custom)
    }
}

/// One turn requested by a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartTurn {
    /// The session the turn belongs to.
    pub session: SessionId,
    /// The prompt text.
    pub prompt: String,
    /// Build, Plan or Ask.
    pub mode: AgentMode,
    /// The engine to run.
    pub engine: EngineKind,
    /// Model override; the mode policy or engine default applies when absent.
    pub model: Option<ModelId>,
    /// Effort override.
    pub effort: Option<EffortLevel>,
    /// Files the user attached. Paths are validated against the project at the daemon edge.
    pub attachments: Vec<PathBuf>,
    /// The plan turn number this Build turn approves.
    pub approves_plan: Option<u32>,
}

/// Sidebar state for one session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    /// No running turn.
    Idle,
    /// A turn is running.
    Running,
    /// A plan is waiting for the user.
    PlanWaiting,
}

/// Per-session composer settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionSettings {
    /// The selected engine.
    pub engine: EngineKind,
    /// The selected model override.
    pub model: Option<ModelId>,
    /// The selected effort override.
    pub effort: Option<EffortLevel>,
    /// The selected composer mode.
    pub mode: AgentMode,
    /// Optional Ask-model override from the session menu.
    pub ask_model: Option<ModelId>,
    /// Optional idle timeout in seconds.
    pub idle_timeout_s: Option<u32>,
    /// The selected Hydra pair, when this session is pair-led.
    pub pair: Option<RecipeId>,
}

impl Default for SessionSettings {
    fn default() -> Self {
        SessionSettings {
            engine: EngineKind::Claude,
            model: None,
            effort: None,
            mode: AgentMode::Build,
            ask_model: None,
            idle_timeout_s: None,
            pair: None,
        }
    }
}

impl SessionSettings {
    /// The engine configuration a turn in this session uses before mode-specific policy.
    /// A valid pair binding replaces the session's own engine, model and effort with the
    /// recipe lead's binding; without a pair the session's own choices apply.
    pub fn effective_engine_spec(&self) -> EngineSpec {
        if let Some(pair) = self.pair.as_ref().and_then(builtin_recipe) {
            return pair.lead.clone();
        }
        EngineSpec {
            engine: self.engine,
            model: self.model.clone(),
            effort: self.effort.clone(),
        }
    }
}

/// A session plus the state the sidebar needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRow {
    /// The stored session identity and title.
    pub session: Session,
    /// Current coarse status.
    pub status: SessionStatus,
    /// Last user or turn activity.
    pub last_active_ms: UnixMs,
    /// Newest checkpoint number, when one exists.
    pub checkpoint: Option<u32>,
    /// Per-session composer settings.
    pub settings: SessionSettings,
}

/// A partial session update. `None` leaves that part unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionPatch {
    /// New title.
    pub title: Option<String>,
    /// Replacement settings.
    pub settings: Option<SessionSettings>,
}

/// A stored turn row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnRow {
    /// Store id.
    pub id: TurnId,
    /// Owning session.
    pub session: SessionId,
    /// Per-session turn number.
    pub n: u32,
    /// Composer mode.
    pub mode: AgentMode,
    /// Engine kind.
    pub engine: EngineKind,
    /// Resolved model override, when one was sent.
    pub model: Option<ModelId>,
    /// Effort override.
    pub effort: Option<EffortLevel>,
    /// When the turn started.
    pub started_ms: UnixMs,
    /// When it ended.
    pub ended_ms: Option<UnixMs>,
    /// Terminal outcome.
    pub outcome: Option<TurnEnd>,
    /// Latest engine resume token learned during the turn.
    pub resume_token: Option<ResumeToken>,
    /// Input tokens reported for the turn.
    pub input_tokens: Option<u64>,
    /// Output tokens reported for the turn.
    pub output_tokens: Option<u64>,
    /// Exact reported cost in microdollars.
    pub cost_usd_micros: Option<u64>,
    /// Checkpoint git ref created after the turn.
    pub checkpoint_ref: Option<String>,
}

/// What the daemon knows when a turn ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnCompletion {
    /// Terminal outcome.
    pub outcome: TurnEnd,
    /// Final cumulative usage.
    pub usage: TokenUsage,
    /// Latest resume token learned during the turn.
    pub resume_token: Option<ResumeToken>,
    /// Checkpoint git ref created after the turn.
    pub checkpoint_ref: Option<String>,
    /// When the turn ended.
    pub ended_ms: UnixMs,
}

/// A model row in the engine picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "choice", rename_all = "snake_case")]
pub enum ModelChoice {
    /// Use the engine's own default model.
    Default,
    /// Use a named model or alias.
    Model {
        /// The validated model id.
        model: ModelId,
    },
    /// The UI offers a validated free-text custom model.
    Custom,
}

/// An agentic-mode event. Store event kinds are the dotted names in `store_kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum AgentEvent {
    /// A turn was accepted and recorded.
    TurnStarted {
        /// The turn row id.
        turn: TurnId,
        /// Per-session turn number.
        n: u32,
        /// Composer mode.
        mode: AgentMode,
        /// Engine kind.
        engine: EngineKind,
        /// Model override after mode policy resolution.
        model: Option<ModelId>,
        /// Effort override.
        effort: Option<EffortLevel>,
        /// The prompt text.
        prompt: String,
        /// Attached files.
        attachments: Vec<PathBuf>,
        /// The plan turn this Build turn approves.
        approves_plan: Option<u32>,
    },
    /// A turn reached its terminal state.
    TurnEnded {
        /// The turn row id.
        turn: TurnId,
        /// How it ended.
        end: TurnEnd,
        /// Final cumulative usage.
        usage: TokenUsage,
    },
    /// A checkpoint was created.
    CheckpointCreated {
        /// Checkpoint number within the session.
        n: u32,
        /// Whether the project is tracked by git.
        tracked: bool,
    },
    /// Files were rewound.
    SessionRewound {
        /// Checkpoint the files were rewound to.
        to: u32,
        /// Number of restored paths.
        restored: u32,
    },
    /// A session row changed.
    SessionUpdated(SessionRow),
}

impl AgentEvent {
    /// The store event kind for this event.
    pub fn store_kind(&self) -> &'static str {
        match self {
            AgentEvent::TurnStarted { .. } => "turn.started",
            AgentEvent::TurnEnded { .. } => "turn.ended",
            AgentEvent::CheckpointCreated { .. } => "checkpoint.created",
            AgentEvent::SessionRewound { .. } => "session.rewound",
            AgentEvent::SessionUpdated(_) => "session.updated",
        }
    }

    /// Map this event to a store [`NewEvent`]. Turn and checkpoint events belong to
    /// the session transcript topic; session rows belong to their project topic, where
    /// sidebar clients subscribe.
    pub fn to_new_event(&self, session: SessionId) -> NewEvent {
        let topic = match self {
            AgentEvent::SessionUpdated(row) => Topic::project(row.session.project),
            _ => Topic::session(session),
        };
        NewEvent {
            topic,
            kind: self.store_kind().to_string(),
            payload: serde_json::to_value(self).unwrap_or(serde_json::Value::Null),
        }
    }
}
