use std::borrow::Cow;
use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::acp::AgentId;
use crate::agent::{EffortLevel, ModelId, TurnRow};
use crate::browser::BrowserAccess;
use crate::engine::EngineKind;
use crate::{NewEvent, SessionId, Topic, UnixMs};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidHydraId {
    #[error("id is empty")]
    Empty,
    #[error("id is longer than 24 characters")]
    TooLong,
    #[error("id must start with a lowercase ASCII letter")]
    BadStart,
    #[error("id may contain only lowercase ASCII letters, digits and hyphens")]
    BadCharacter,
}

fn validate_key(value: &str) -> Result<(), InvalidHydraId> {
    if value.is_empty() {
        return Err(InvalidHydraId::Empty);
    }
    if value.len() > 24 {
        return Err(InvalidHydraId::TooLong);
    }
    let mut bytes = value.bytes();
    if !bytes.next().is_some_and(|b| b.is_ascii_lowercase()) {
        return Err(InvalidHydraId::BadStart);
    }
    if !bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
        return Err(InvalidHydraId::BadCharacter);
    }
    Ok(())
}

/// Validated id of a head role: `[a-z][a-z0-9-]{0,23}`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct RoleId(Cow<'static, str>);

impl RoleId {
    const fn borrowed(value: &'static str) -> Self {
        RoleId(Cow::Borrowed(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RoleId {
    type Error = InvalidHydraId;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        validate_key(&value)?;
        Ok(RoleId(Cow::Owned(value)))
    }
}

impl TryFrom<&str> for RoleId {
    type Error = InvalidHydraId;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::try_from(value.to_owned())
    }
}

impl FromStr for RoleId {
    type Err = InvalidHydraId;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_from(value)
    }
}

impl<'de> Deserialize<'de> for RoleId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::try_from(value).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct RecipeId(Cow<'static, str>);

impl RecipeId {
    const fn borrowed(value: &'static str) -> Self {
        RecipeId(Cow::Borrowed(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RecipeId {
    type Error = InvalidHydraId;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        validate_key(&value)?;
        Ok(RecipeId(Cow::Owned(value)))
    }
}

impl TryFrom<&str> for RecipeId {
    type Error = InvalidHydraId;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::try_from(value.to_owned())
    }
}

impl FromStr for RecipeId {
    type Err = InvalidHydraId;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_from(value)
    }
}

impl<'de> Deserialize<'de> for RecipeId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::try_from(value).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct HeadId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidHeadSlug {
    #[error("head slug is too short")]
    TooShort,
    #[error("head slug is longer than 64 characters")]
    TooLong,
    #[error("head slug must start with a lowercase ASCII letter")]
    BadStart,
    #[error("head slug contains a path-unsafe character")]
    BadCharacter,
    #[error("head slug has a badly placed hyphen")]
    BadHyphen,
}

fn validate_slug(value: &str) -> Result<(), InvalidHeadSlug> {
    if value.len() < 3 {
        return Err(InvalidHeadSlug::TooShort);
    }
    if value.len() > 64 {
        return Err(InvalidHeadSlug::TooLong);
    }
    if !value.bytes().next().is_some_and(|b| b.is_ascii_lowercase()) {
        return Err(InvalidHeadSlug::BadStart);
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(InvalidHeadSlug::BadCharacter);
    }
    if value.ends_with('-') || value.contains("--") {
        return Err(InvalidHeadSlug::BadHyphen);
    }
    Ok(())
}

/// A unique-per-project, path-safe head slug such as `h1-pagination-query`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct HeadSlug(String);

impl HeadSlug {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl TryFrom<String> for HeadSlug {
    type Error = InvalidHeadSlug;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        validate_slug(&value)?;
        Ok(HeadSlug(value))
    }
}

impl TryFrom<&str> for HeadSlug {
    type Error = InvalidHeadSlug;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::try_from(value.to_owned())
    }
}

impl FromStr for HeadSlug {
    type Err = InvalidHeadSlug;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_from(value)
    }
}

impl<'de> Deserialize<'de> for HeadSlug {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::try_from(value).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineSpec {
    pub engine: EngineKind,
    pub model: Option<ModelId>,
    pub effort: Option<EffortLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Edit,
    ReadOnly,
}

#[derive(Debug, Clone)]
pub struct Role {
    pub id: RoleId,
    pub label: &'static str,
    pub access: Access,
    pub verb: &'static str,
    pub instructions: &'static str,
}

/// The five roles a pair can bind. The same const feeds validation, MCP schemas and UI.
pub const ROLES: [Role; 5] = [
    Role {
        id: RoleId::borrowed("worker"),
        label: "Worker",
        access: Access::Edit,
        verb: "building",
        instructions: "Work only in this folder; commit early (`git add -A && git commit`); never push; never touch `.git`. Implement the brief with targeted edits, run the relevant checks, and report files changed and verification.",
    },
    Role {
        id: RoleId::borrowed("tester"),
        label: "Tester",
        access: Access::Edit,
        verb: "testing",
        instructions: "Work only in this folder; commit early (`git add -A && git commit`); never push; never touch `.git`. Write and run the tests named in the brief. Touch non-test code only when the brief explicitly says to.",
    },
    Role {
        id: RoleId::borrowed("reviewer"),
        label: "Reviewer",
        access: Access::ReadOnly,
        verb: "reviewing",
        instructions: "Work only in this folder; commit early (`git add -A && git commit`); never push; never touch `.git`. Review the diff read-only. Report concrete findings in priority order; do not edit files.",
    },
    Role {
        id: RoleId::borrowed("architect"),
        label: "Architect",
        access: Access::ReadOnly,
        verb: "planning",
        instructions: "Work only in this folder; commit early (`git add -A && git commit`); never push; never touch `.git`. Produce a plan only. Read the code you cite and do not edit files.",
    },
    Role {
        id: RoleId::borrowed("scout"),
        label: "Scout",
        access: Access::ReadOnly,
        verb: "exploring",
        instructions: "Work only in this folder; commit early (`git add -A && git commit`); never push; never touch `.git`. Explore read-only and answer with file references. Do not edit files.",
    },
];

pub fn role(id: &RoleId) -> Option<Role> {
    ROLES.into_iter().find(|role| &role.id == id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadsConfig {
    Uniform(EngineSpec),
    PerRole(BTreeMap<RoleId, EngineSpec>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HydraPair {
    pub id: RecipeId,
    pub label: String,
    pub lead: EngineSpec,
    pub heads: HeadsConfig,
    /// Hard cap on live heads; there is no hidden queue.
    pub max_heads: u8,
}

fn model(text: &str) -> Option<ModelId> {
    ModelId::try_from(text).ok()
}

fn effort(text: &str) -> Option<EffortLevel> {
    EffortLevel::try_from(text).ok()
}

fn spec(engine: EngineKind, model: Option<ModelId>, effort: Option<EffortLevel>) -> EngineSpec {
    EngineSpec {
        engine,
        model,
        effort,
        agent: None,
    }
}

fn claude(model: &str, effort: &str) -> EngineSpec {
    spec(EngineKind::Claude, self::model(model), self::effort(effort))
}

static RECIPES: LazyLock<Vec<HydraPair>> = LazyLock::new(|| {
    let lead = claude("opus", "high");
    let mut sonnet_roles = BTreeMap::new();
    for id in ["worker", "tester", "reviewer", "architect"] {
        sonnet_roles.insert(RoleId::borrowed(id), claude("sonnet", "medium"));
    }
    sonnet_roles.insert(RoleId::borrowed("scout"), claude("haiku", "low"));
    vec![
        HydraPair {
            id: RecipeId::borrowed("opus-codex"),
            label: "Opus leads Codex ×2".to_owned(),
            lead: lead.clone(),
            heads: HeadsConfig::Uniform(spec(EngineKind::Codex, None, effort("medium"))),
            max_heads: 2,
        },
        HydraPair {
            id: RecipeId::borrowed("opus-sonnet"),
            label: "Opus leads Sonnet ×3".to_owned(),
            lead: lead.clone(),
            heads: HeadsConfig::PerRole(sonnet_roles),
            max_heads: 3,
        },
        HydraPair {
            id: RecipeId::borrowed("opus-opencode"),
            label: "Opus leads OpenCode ×2".to_owned(),
            lead,
            heads: HeadsConfig::Uniform(EngineSpec {
                agent: AgentId::try_from("opencode").ok(),
                ..spec(EngineKind::Acp, None, None)
            }),
            max_heads: 2,
        },
    ]
});

/// The built-in pair recipes. `opus-codex` is first and is the default.
pub fn builtin_recipes() -> &'static [HydraPair] {
    &RECIPES
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PairError {
    #[error("unknown pair recipe `{}`", .0.as_str())]
    NoSuchRecipe(RecipeId),
    #[error("pair has roles: {available}")]
    NoSuchRole { role: RoleId, available: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairRoleView {
    pub id: RoleId,
    pub label: String,
    pub access: Access,
    pub verb: String,
    pub spec: EngineSpec,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairView {
    pub id: RecipeId,
    pub label: String,
    pub lead: EngineSpec,
    pub max_heads: u8,
    pub roles: Vec<PairRoleView>,
}

impl HydraPair {
    pub fn engine_for(&self, role_id: &RoleId) -> Result<EngineSpec, PairError> {
        match &self.heads {
            HeadsConfig::Uniform(spec) if role(role_id).is_some() => Ok(spec.clone()),
            HeadsConfig::Uniform(_) => Err(self.no_such_role(role_id)),
            HeadsConfig::PerRole(map) => map
                .get(role_id)
                .cloned()
                .ok_or_else(|| self.no_such_role(role_id)),
        }
    }

    fn no_such_role(&self, role_id: &RoleId) -> PairError {
        let available = match &self.heads {
            HeadsConfig::Uniform(_) => ROLES
                .iter()
                .map(|role| role.id.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            HeadsConfig::PerRole(map) => map
                .keys()
                .map(RoleId::as_str)
                .collect::<Vec<_>>()
                .join(", "),
        };
        PairError::NoSuchRole {
            role: role_id.clone(),
            available,
        }
    }

    pub fn view(&self) -> PairView {
        let roles = ROLES
            .iter()
            .filter_map(|role| {
                self.engine_for(&role.id).ok().map(|spec| PairRoleView {
                    id: role.id.clone(),
                    label: role.label.to_owned(),
                    access: role.access,
                    verb: role.verb.to_owned(),
                    spec,
                })
            })
            .collect();
        PairView {
            id: self.id.clone(),
            label: self.label.clone(),
            lead: self.lead.clone(),
            max_heads: self.max_heads,
            roles,
        }
    }
}

pub fn builtin_recipe(id: &RecipeId) -> Option<&'static HydraPair> {
    builtin_recipes().iter().find(|pair| &pair.id == id)
}

/// A lead request to create a head. Binding by construction: there is no engine,
/// model or effort field here, and unknown fields are rejected at the IPC boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateHead {
    pub role: RoleId,
    pub brief: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum HeadCall {
    Create(CreateHead),
    Wait(WaitHeads),
    Send {
        head: HeadId,
        message: String,
    },
    List,
    Interrupt {
        head: HeadId,
    },
    Close {
        head: HeadId,
        discard: bool,
    },
    Merge {
        head: HeadId,
    },
    /// Read a head diff. User only.
    Diff {
        head: HeadId,
    },
    /// Open a head worktree in the file manager. User only.
    Open {
        head: HeadId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitHeads {
    /// Heads to wait for; `None` means all of the lead's live heads.
    pub ids: Option<Vec<HeadId>>,
    pub mode: WaitMode,
    pub budget_s: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitMode {
    Any,
    All,
}

/// Derived lifecycle phase of a head. Never stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeadPhase {
    Running,
    Done,
    Paused,
    Failed,
    Escaped,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadRow {
    pub id: HeadId,
    pub lead: SessionId,
    pub session: SessionId,
    pub slug: HeadSlug,
    pub role: RoleId,
    pub spec: EngineSpec,
    pub branch: Option<String>,
    pub phase: HeadPhase,
    pub now: Option<String>,
    pub added: u32,
    pub removed: u32,
    pub commits: u32,
    pub merged: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NoticeId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    Done,
    Interrupted,
    Failed,
    Escaped,
    Merged,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub id: NoticeId,
    pub lead: SessionId,
    pub head: HeadId,
    pub kind: NoticeKind,
    /// One-line text safe to prefix into the next lead prompt.
    pub text: String,
    pub created_ms: UnixMs,
    pub delivered_ms: Option<UnixMs>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewNotice {
    pub lead: SessionId,
    pub head: HeadId,
    pub kind: NoticeKind,
    pub text: String,
    pub created_ms: UnixMs,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadSummary {
    pub row: HeadRow,
    /// Last assistant or notice text, capped at 4 KiB by the service.
    pub last_message: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitResult {
    pub settled: Vec<HeadSummary>,
    pub pending: Vec<HeadId>,
    pub timed_out: bool,
    pub notices: Vec<Notice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum MergeOutcome {
    Merged {
        files: u32,
        added: u32,
        removed: u32,
    },
    AlreadyMerged,
    NothingToMerge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum MergeRefused {
    Conflict { files: Vec<String> },
    NotSettled,
    Escaped,
    TreeBusy,
    NoGit,
    ReadOnlyHead,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadDiffFile {
    pub path: String,
    pub added: u32,
    pub removed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadDiff {
    pub head: HeadId,
    pub patch: String,
    pub files: Vec<HeadDiffFile>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadsView {
    pub pair: Option<PairView>,
    pub heads: Vec<HeadRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "r", rename_all = "snake_case")]
pub enum HeadReply {
    Created(HeadRow),
    Waited(WaitResult),
    Sent(HeadRow),
    Listed(HeadsView),
    Interrupted(HeadRow),
    Closed,
    Merged(MergeOutcome),
    Diff(HeadDiff),
    Opened,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    Lead(SessionId),
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HeadError {
    #[error("{actor} may not {action}")]
    NotAuthorized {
        actor: &'static str,
        action: &'static str,
    },
    #[error("no such head")]
    NoSuchHead,
    #[error(transparent)]
    Pair(#[from] PairError),
}

/// Authorize the actor-independent part of a call. Head ownership is checked by the
/// service against the row; this pure function owns only the actor/call matrix.
pub fn authorize(actor: Actor, call: &HeadCall) -> Result<(), HeadError> {
    let lead_only = matches!(
        call,
        HeadCall::Create(_) | HeadCall::Wait(_) | HeadCall::Merge { .. }
    );
    let user_only = matches!(call, HeadCall::Diff { .. } | HeadCall::Open { .. });
    let allowed = match actor {
        Actor::Lead(_) => !user_only,
        Actor::User => !lead_only,
    };
    if allowed {
        Ok(())
    } else {
        let actor = match actor {
            Actor::Lead(_) => "lead",
            Actor::User => "user",
        };
        let action = match call {
            HeadCall::Create(_) => "create heads",
            HeadCall::Wait(_) => "wait for heads",
            HeadCall::Send { .. } => "message heads",
            HeadCall::List => "list heads",
            HeadCall::Interrupt { .. } => "interrupt heads",
            HeadCall::Close { .. } => "close heads",
            HeadCall::Merge { .. } => "merge heads",
            HeadCall::Diff { .. } => "diff heads",
            HeadCall::Open { .. } => "open heads",
        };
        Err(HeadError::NotAuthorized { actor, action })
    }
}

/// Stored head row. Phase is not stored; derive it with [`derive_phase`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadRecord {
    pub id: HeadId,
    pub lead: SessionId,
    pub session: SessionId,
    pub slug: HeadSlug,
    pub role: RoleId,
    pub spec: EngineSpec,
    pub branch: Option<String>,
    pub base_oid: Option<String>,
    pub merged_tip: Option<String>,
    pub pending_message: Option<String>,
    pub created_ms: UnixMs,
    pub closed_ms: Option<UnixMs>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewHead {
    pub lead: SessionId,
    pub session: SessionId,
    pub slug: HeadSlug,
    pub role: RoleId,
    pub spec: EngineSpec,
    pub branch: Option<String>,
    pub base_oid: Option<String>,
    pub created_ms: UnixMs,
}

/// Partial head update. `None` leaves a field unchanged; `pending_message` uses a
/// nested option so it can be cleared.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeadPatch {
    pub branch: Option<String>,
    pub base_oid: Option<String>,
    pub merged_tip: Option<String>,
    pub pending_message: Option<Option<String>>,
    pub closed_ms: Option<UnixMs>,
}

/// Derive the public phase from stored state plus live turn state. Closed wins over
/// escape, escape wins over a still-running process, and a missing or stale open turn
/// is resumable (`Paused`) rather than a success or failure.
pub fn derive_phase(
    rec: &HeadRecord,
    last: Option<&TurnRow>,
    running: bool,
    escaped: bool,
) -> HeadPhase {
    use crate::engine::TurnEnd;

    if rec.closed_ms.is_some() {
        return HeadPhase::Closed;
    }
    if escaped {
        return HeadPhase::Escaped;
    }
    if running {
        return HeadPhase::Running;
    }
    let Some(last) = last else {
        return HeadPhase::Paused;
    };
    if last.ended_ms.is_none() {
        return HeadPhase::Paused;
    }
    match &last.outcome {
        Some(TurnEnd::Completed { .. }) => HeadPhase::Done,
        Some(TurnEnd::Interrupted) => HeadPhase::Paused,
        Some(TurnEnd::TimedOut { .. } | TurnEnd::Failed { .. }) | None => HeadPhase::Failed,
    }
}

/// Which tool groups one turn-scoped MCP capability may use. Every turn with an MCP
/// attachment has the read-only index tool; pair-lead Build turns also have Hydra tools.
/// Browser access is part of the scope so the MCP tool list, the service access check and
/// every engine's allow-list always come from one value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct McpScope {
    heads: bool,
    browser: BrowserAccess,
}

impl McpScope {
    pub const fn index_only() -> Self {
        Self {
            heads: false,
            browser: BrowserAccess::None,
        }
    }

    pub const fn heads_and_index() -> Self {
        Self {
            heads: true,
            browser: BrowserAccess::None,
        }
    }

    pub const fn with_browser(mut self, browser: BrowserAccess) -> Self {
        self.browser = browser;
        self
    }

    pub fn allows_heads(self) -> bool {
        self.heads
    }

    pub fn allows_index(self) -> bool {
        true
    }

    pub fn browser_access(self) -> BrowserAccess {
        self.browser
    }

    pub fn tool_names(self) -> Vec<&'static str> {
        let mut names = Vec::new();
        if self.allows_heads() {
            names.extend([
                "subagent_create",
                "subagent_wait",
                "subagent_send",
                "subagent_list",
                "subagent_interrupt",
                "subagent_close",
                "subagent_merge",
            ]);
        }
        if self.allows_index() {
            names.push("codegraph_explore");
        }
        names.extend(self.browser.tool_names());
        names
    }

    pub fn engine_tool_names(self) -> Vec<String> {
        self.tool_names()
            .into_iter()
            .map(|name| format!("mcp__forge__{name}"))
            .collect()
    }

    /// The stable value passed to `forge mcp-serve --tool-groups`.
    pub fn as_tool_groups(self) -> &'static str {
        match (self.heads, self.browser) {
            (false, BrowserAccess::None) => "index",
            (true, BrowserAccess::None) => "heads,index",
            (false, BrowserAccess::ReadOnly) => "index,browser_readonly",
            (true, BrowserAccess::ReadOnly) => "heads,index,browser_readonly",
            (false, BrowserAccess::Full) => "index,browser_full",
            (true, BrowserAccess::Full) => "heads,index,browser_full",
        }
    }

    pub fn from_tool_groups(raw: &str) -> Option<Self> {
        match raw {
            "index" => Some(Self::index_only()),
            "heads,index" => Some(Self::heads_and_index()),
            "index,browser_readonly" => {
                Some(Self::index_only().with_browser(BrowserAccess::ReadOnly))
            }
            "heads,index,browser_readonly" => {
                Some(Self::heads_and_index().with_browser(BrowserAccess::ReadOnly))
            }
            "index,browser_full" => Some(Self::index_only().with_browser(BrowserAccess::Full)),
            "heads,index,browser_full" => {
                Some(Self::heads_and_index().with_browser(BrowserAccess::Full))
            }
            _ => None,
        }
    }
}

/// Turn-scoped capability that lets one agent turn use the MCP tools in its scope. The
/// value is 128 bits encoded as 32 lowercase hex characters. It is never logged or persisted.
#[derive(Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct McpCap(String);

impl std::fmt::Debug for McpCap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("McpCap(<redacted>)")
    }
}

impl McpCap {
    /// The hex text, for placing in a child process argv exactly once.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for McpCap {
    type Error = InvalidMcpCap;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.len() == 32 && value.bytes().all(|b| b.is_ascii_hexdigit()) {
            Ok(McpCap(value.to_ascii_lowercase()))
        } else {
            Err(InvalidMcpCap)
        }
    }
}

impl TryFrom<&str> for McpCap {
    type Error = InvalidMcpCap;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::try_from(value.to_owned())
    }
}

impl<'de> Deserialize<'de> for McpCap {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::try_from(value).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("head capability must be 32 hexadecimal characters")]
pub struct InvalidMcpCap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum HeadEvent {
    Created {
        head: HeadRow,
    },
    Phase {
        head: HeadId,
        phase: HeadPhase,
    },
    Stats {
        head: HeadId,
        added: u32,
        removed: u32,
        commits: u32,
    },
    Merged {
        head: HeadId,
        outcome: MergeOutcome,
    },
    Notice {
        notice: Notice,
    },
    Closed {
        head: HeadId,
    },
    Escape {
        head: HeadId,
        reason: String,
    },
}

impl HeadEvent {
    pub fn store_kind(&self) -> &'static str {
        match self {
            HeadEvent::Created { .. } => "head.created",
            HeadEvent::Phase { .. } => "head.phase",
            HeadEvent::Stats { .. } => "head.stats",
            HeadEvent::Merged { .. } => "head.merged",
            HeadEvent::Notice { .. } => "head.notice",
            HeadEvent::Closed { .. } => "head.closed",
            HeadEvent::Escape { .. } => "head.escape",
        }
    }

    pub fn to_new_event(&self, lead: SessionId) -> NewEvent {
        NewEvent {
            topic: Topic::heads(lead),
            kind: self.store_kind().to_owned(),
            payload: serde_json::to_value(self).unwrap_or(serde_json::Value::Null),
        }
    }
}
