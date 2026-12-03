//! Hydra domain types: pairs, roles, head rows, calls and events. This module is
//! pure data and policy; worktrees, processes and IPC live behind their own crates.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::agent::{EffortLevel, ModelId, TurnRow};
use crate::browser::BrowserAccess;
use crate::engine::EngineKind;
use crate::{NewEvent, SessionId, Topic, UnixMs};

/// Why a role or recipe id is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidHydraId {
    /// The value is empty.
    #[error("id is empty")]
    Empty,
    /// The value is longer than 24 characters.
    #[error("id is longer than 24 characters")]
    TooLong,
    /// The first character is not a lowercase ASCII letter.
    #[error("id must start with a lowercase ASCII letter")]
    BadStart,
    /// A later character is not a lowercase ASCII letter, digit or hyphen.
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

    /// The role id text.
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

/// Validated id of a built-in Hydra recipe.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct RecipeId(Cow<'static, str>);

impl RecipeId {
    const fn borrowed(value: &'static str) -> Self {
        RecipeId(Cow::Borrowed(value))
    }

    /// The recipe id text.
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

/// Id of a head (a row id in the store).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct HeadId(pub i64);

/// Why a head slug is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidHeadSlug {
    /// The slug is empty or shorter than three characters.
    #[error("head slug is too short")]
    TooShort,
    /// The slug is longer than 64 characters.
    #[error("head slug is longer than 64 characters")]
    TooLong,
    /// The first character is not a lowercase ASCII letter.
    #[error("head slug must start with a lowercase ASCII letter")]
    BadStart,
    /// The slug contains a character outside lowercase ASCII letters, digits and hyphens.
    #[error("head slug contains a path-unsafe character")]
    BadCharacter,
    /// The slug ends with a hyphen or contains two hyphens together.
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
    /// The slug text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consume the slug and return its text.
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

/// The engine configuration bound to a lead or head by a pair recipe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineSpec {
    /// Which engine runs.
    pub engine: EngineKind,
    /// Optional model id or alias.
    pub model: Option<ModelId>,
    /// Optional effort level.
    pub effort: Option<EffortLevel>,
}

/// Whether a role may edit files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// The head edits in its own worktree in Build mode.
    Edit,
    /// The head reads in the lead checkout in ReadOnly mode.
    ReadOnly,
}

/// One built-in role. Instructions are static data, not a prompt template engine.
#[derive(Debug, Clone)]
pub struct Role {
    /// Stable role id.
    pub id: RoleId,
    /// Human-facing role label.
    pub label: &'static str,
    /// Edit or read-only access.
    pub access: Access,
    /// Present-tense verb used in compact status text.
    pub verb: &'static str,
    /// Standing instructions prepended to every brief.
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

/// One built-in role by id.
pub fn role(id: &RoleId) -> Option<Role> {
    ROLES.into_iter().find(|role| &role.id == id)
}

/// How head engine specs are assigned inside a pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadsConfig {
    /// Every role uses the same engine spec.
    Uniform(EngineSpec),
    /// Explicit spec per supported role.
    PerRole(BTreeMap<RoleId, EngineSpec>),
}

/// A lead configuration plus the head bindings and live-head cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HydraPair {
    /// Stable recipe id.
    pub id: RecipeId,
    /// Human-facing label.
    pub label: String,
    /// Lead engine configuration.
    pub lead: EngineSpec,
    /// Head engine configuration.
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
            heads: HeadsConfig::Uniform(spec(EngineKind::Opencode, None, None)),
            max_heads: 2,
        },
    ]
});

/// The built-in pair recipes. `opus-codex` is first and is the default.
pub fn builtin_recipes() -> &'static [HydraPair] {
    &RECIPES
}

/// A pair lookup or binding failure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PairError {
    /// No built-in recipe has this id.
    #[error("unknown pair recipe `{}`", .0.as_str())]
    NoSuchRecipe(RecipeId),
    /// The pair does not bind the requested role.
    #[error("pair has roles: {available}")]
    NoSuchRole {
        /// The role that was requested.
        role: RoleId,
        /// Comma-separated roles the pair supports.
        available: String,
    },
}

/// Role information after pair binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairRoleView {
    /// Role id.
    pub id: RoleId,
    /// Human-facing label.
    pub label: String,
    /// Edit or read-only access.
    pub access: Access,
    /// Present-tense status verb.
    pub verb: String,
    /// Engine configuration bound by the pair.
    pub spec: EngineSpec,
}

/// A serializable view of a pair for tool schemas and UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairView {
    /// Recipe id.
    pub id: RecipeId,
    /// Human-facing label.
    pub label: String,
    /// Lead engine configuration.
    pub lead: EngineSpec,
    /// Hard live-head cap.
    pub max_heads: u8,
    /// Roles this pair supports, in built-in role order.
    pub roles: Vec<PairRoleView>,
}

impl HydraPair {
    /// Resolve the engine binding for one role.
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

    /// The serializable pair view.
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

/// One built-in recipe by id.
pub fn builtin_recipe(id: &RecipeId) -> Option<&'static HydraPair> {
    builtin_recipes().iter().find(|pair| &pair.id == id)
}

/// A lead request to create a head. Binding by construction: there is no engine,
/// model or effort field here, and unknown fields are rejected at the IPC boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateHead {
    /// The role to run.
    pub role: RoleId,
    /// The task brief.
    pub brief: String,
    /// Optional human-facing short name.
    pub name: Option<String>,
}

/// Everything a lead or user can ask the head service to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum HeadCall {
    /// Create a head and start its first turn.
    Create(CreateHead),
    /// Wait for heads to settle.
    Wait(WaitHeads),
    /// Send a message to a head.
    Send {
        /// The head.
        head: HeadId,
        /// The message.
        message: String,
    },
    /// List the lead's heads.
    List,
    /// Interrupt a running head.
    Interrupt {
        /// The head.
        head: HeadId,
    },
    /// Close a head, optionally discarding unmerged work.
    Close {
        /// The head.
        head: HeadId,
        /// Delete the unmerged branch too.
        discard: bool,
    },
    /// Merge a settled head into the lead checkout.
    Merge {
        /// The head.
        head: HeadId,
    },
    /// Read a head diff. User only.
    Diff {
        /// The head.
        head: HeadId,
    },
    /// Open a head worktree in the file manager. User only.
    Open {
        /// The head.
        head: HeadId,
    },
}

/// One wait request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitHeads {
    /// Heads to wait for; `None` means all of the lead's live heads.
    pub ids: Option<Vec<HeadId>>,
    /// Return after the first settle or after all settle.
    pub mode: WaitMode,
    /// Client budget in seconds.
    pub budget_s: Option<u32>,
}

/// Wait completion mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitMode {
    /// Any one settled head is enough.
    Any,
    /// Wait until every selected head is settled.
    All,
}

/// Derived lifecycle phase of a head. Never stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeadPhase {
    /// A turn is live.
    Running,
    /// The last turn completed.
    Done,
    /// Interrupted or otherwise resumable with no live turn.
    Paused,
    /// The last turn failed or timed out.
    Failed,
    /// The head wrote outside its fence.
    Escaped,
    /// The head was closed.
    Closed,
}

/// Public head card row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadRow {
    /// Head id.
    pub id: HeadId,
    /// Lead session id.
    pub lead: SessionId,
    /// Head session id.
    pub session: SessionId,
    /// Unique slug.
    pub slug: HeadSlug,
    /// Bound role.
    pub role: RoleId,
    /// Bound engine spec.
    pub spec: EngineSpec,
    /// Git branch, when the head has a worktree.
    pub branch: Option<String>,
    /// Derived phase.
    pub phase: HeadPhase,
    /// Current activity summary.
    pub now: Option<String>,
    /// Added lines in the worktree diff.
    pub added: u32,
    /// Removed lines in the worktree diff.
    pub removed: u32,
    /// Commit count ahead of the merge base.
    pub commits: u32,
    /// Whether the latest tip was merged.
    pub merged: bool,
}

/// Id of one lead notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NoticeId(pub i64);

/// Semantic kind of a lead notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    /// A head finished its turn.
    Done,
    /// A head was interrupted and paused.
    Interrupted,
    /// A head turn failed.
    Failed,
    /// A head escaped its fence.
    Escaped,
    /// A head was merged.
    Merged,
    /// A head was closed.
    Closed,
}

/// One durable notice for a lead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    /// Notice id.
    pub id: NoticeId,
    /// Lead session id.
    pub lead: SessionId,
    /// Head the notice is about.
    pub head: HeadId,
    /// Semantic kind.
    pub kind: NoticeKind,
    /// One-line text safe to prefix into the next lead prompt.
    pub text: String,
    /// Creation time.
    pub created_ms: UnixMs,
    /// Delivery time, or `None` while undelivered.
    pub delivered_ms: Option<UnixMs>,
}

/// Input for storing one notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewNotice {
    /// Lead session id.
    pub lead: SessionId,
    /// Head the notice is about.
    pub head: HeadId,
    /// Semantic kind.
    pub kind: NoticeKind,
    /// One-line text.
    pub text: String,
    /// Creation time.
    pub created_ms: UnixMs,
}

/// One settled head in a wait result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadSummary {
    /// Public row.
    pub row: HeadRow,
    /// Last assistant or notice text, capped at 4 KiB by the service.
    pub last_message: String,
    /// Files touched by the head diff.
    pub files: Vec<String>,
}

/// Result of one wait call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitResult {
    /// Settled heads.
    pub settled: Vec<HeadSummary>,
    /// Selected heads still running.
    pub pending: Vec<HeadId>,
    /// Whether the budget elapsed.
    pub timed_out: bool,
    /// Notices delivered by this call.
    pub notices: Vec<Notice>,
}

/// Merge success states.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum MergeOutcome {
    /// New changes were applied to the lead working tree.
    Merged {
        /// Number of files touched.
        files: u32,
        /// Added lines.
        added: u32,
        /// Removed lines.
        removed: u32,
    },
    /// This tip was already merged.
    AlreadyMerged,
    /// The diff was empty.
    NothingToMerge,
}

/// Why a merge was refused before anything was written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum MergeRefused {
    /// The patch does not apply cleanly.
    Conflict {
        /// Conflicting paths.
        files: Vec<String>,
    },
    /// The head is not settled.
    NotSettled,
    /// The head escaped its fence.
    Escaped,
    /// Another session is using the lead work tree.
    TreeBusy,
    /// The project is not a git repository.
    NoGit,
    /// Read-only heads have no worktree diff to merge.
    ReadOnlyHead,
}

/// One file in a head diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadDiffFile {
    /// Path inside the repository.
    pub path: String,
    /// Added lines.
    pub added: u32,
    /// Removed lines.
    pub removed: u32,
}

/// A capped unified diff for the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadDiff {
    /// Head id.
    pub head: HeadId,
    /// Unified patch text, capped by the service.
    pub patch: String,
    /// Per-file statistics.
    pub files: Vec<HeadDiffFile>,
    /// Whether the patch was truncated.
    pub truncated: bool,
}

/// Public list response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadsView {
    /// Pair view, when the lead session has one.
    pub pair: Option<PairView>,
    /// Head rows, oldest first.
    pub heads: Vec<HeadRow>,
}

/// Successful head-service answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "r", rename_all = "snake_case")]
pub enum HeadReply {
    /// A head was created.
    Created(HeadRow),
    /// A wait completed or timed out.
    Waited(WaitResult),
    /// A message was accepted.
    Sent(HeadRow),
    /// Heads were listed.
    Listed(HeadsView),
    /// The head was interrupted.
    Interrupted(HeadRow),
    /// The head was closed.
    Closed,
    /// Merge completed or was already done.
    Merged(MergeOutcome),
    /// Diff response.
    Diff(HeadDiff),
    /// The worktree was opened.
    Opened,
}

/// Who is calling the head service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    /// A lead session through its turn-scoped capability.
    Lead(SessionId),
    /// The local user through the authenticated UI.
    User,
}

/// Domain authorization failure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HeadError {
    /// The actor may not perform this operation.
    #[error("{actor} may not {action}")]
    NotAuthorized {
        /// Actor kind.
        actor: &'static str,
        /// Operation.
        action: &'static str,
    },
    /// The head does not exist or does not belong to the calling lead.
    #[error("no such head")]
    NoSuchHead,
    /// Pair validation failed.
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
    /// Head id.
    pub id: HeadId,
    /// Lead session id.
    pub lead: SessionId,
    /// Head session id.
    pub session: SessionId,
    /// Unique slug.
    pub slug: HeadSlug,
    /// Bound role.
    pub role: RoleId,
    /// Bound engine spec.
    pub spec: EngineSpec,
    /// Git branch, when the head has a worktree.
    pub branch: Option<String>,
    /// Git object the worktree started from.
    pub base_oid: Option<String>,
    /// Newest tip already applied to the lead checkout.
    pub merged_tip: Option<String>,
    /// One queued message for a running head.
    pub pending_message: Option<String>,
    /// Creation time.
    pub created_ms: UnixMs,
    /// Close time.
    pub closed_ms: Option<UnixMs>,
}

/// Input for inserting a head row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewHead {
    /// Lead session id.
    pub lead: SessionId,
    /// Head session id.
    pub session: SessionId,
    /// Unique slug.
    pub slug: HeadSlug,
    /// Bound role.
    pub role: RoleId,
    /// Bound engine spec.
    pub spec: EngineSpec,
    /// Git branch, when the head has a worktree.
    pub branch: Option<String>,
    /// Git object the worktree starts from.
    pub base_oid: Option<String>,
    /// Creation time.
    pub created_ms: UnixMs,
}

/// Partial head update. `None` leaves a field unchanged; `pending_message` uses a
/// nested option so it can be cleared.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeadPatch {
    /// Set the branch.
    pub branch: Option<String>,
    /// Set the base object.
    pub base_oid: Option<String>,
    /// Set the newest merged tip.
    pub merged_tip: Option<String>,
    /// Set or clear the pending message.
    pub pending_message: Option<Option<String>>,
    /// Set the close time.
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
    /// Only the read-only code-index tool.
    pub const fn index_only() -> Self {
        Self {
            heads: false,
            browser: BrowserAccess::None,
        }
    }

    /// Both Hydra head tools and the read-only code-index tool.
    pub const fn heads_and_index() -> Self {
        Self {
            heads: true,
            browser: BrowserAccess::None,
        }
    }

    /// Return this scope with browser access added or replaced.
    pub const fn with_browser(mut self, browser: BrowserAccess) -> Self {
        self.browser = browser;
        self
    }

    /// Whether the Hydra `subagent_*` group is allowed.
    pub fn allows_heads(self) -> bool {
        self.heads
    }

    /// Whether the code-index group is allowed. Currently every scope has it.
    pub fn allows_index(self) -> bool {
        true
    }

    /// Browser access carried by this scope.
    pub fn browser_access(self) -> BrowserAccess {
        self.browser
    }

    /// Unprefixed tool names in this scope.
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

    /// Engine-facing MCP tool names in this scope.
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

    /// Parse the stable `--tool-groups` value.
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

/// Why a capability string is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("head capability must be 32 hexadecimal characters")]
pub struct InvalidMcpCap;

/// A durable event on the `heads:<lead>` topic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum HeadEvent {
    /// A head was created.
    Created {
        /// Public row.
        head: HeadRow,
    },
    /// Derived phase changed.
    Phase {
        /// Head id.
        head: HeadId,
        /// New phase.
        phase: HeadPhase,
    },
    /// Diff statistics changed.
    Stats {
        /// Head id.
        head: HeadId,
        /// Added lines.
        added: u32,
        /// Removed lines.
        removed: u32,
        /// Commits ahead of the merge base.
        commits: u32,
    },
    /// A merge completed.
    Merged {
        /// Head id.
        head: HeadId,
        /// Merge outcome.
        outcome: MergeOutcome,
    },
    /// A notice was queued.
    Notice {
        /// The notice.
        notice: Notice,
    },
    /// A head was closed.
    Closed {
        /// Head id.
        head: HeadId,
    },
    /// A head escaped its fence.
    Escape {
        /// Head id.
        head: HeadId,
        /// Short audit reason.
        reason: String,
    },
}

impl HeadEvent {
    /// Store event kind for this event.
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

    /// Map this event to a store event on the lead's heads topic.
    pub fn to_new_event(&self, lead: SessionId) -> NewEvent {
        NewEvent {
            topic: Topic::heads(lead),
            kind: self.store_kind().to_owned(),
            payload: serde_json::to_value(self).unwrap_or(serde_json::Value::Null),
        }
    }
}
