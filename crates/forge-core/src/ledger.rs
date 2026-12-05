use serde::{Deserialize, Serialize};

use crate::{SessionId, UnixMs};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    pub goal: String,
    pub phase: String,
    #[serde(default)]
    pub phase_reason: Option<String>,
    pub next: String,
    #[serde(default)]
    pub decisions: Vec<String>,
    #[serde(default)]
    pub questions: Vec<String>,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub tried: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerView {
    pub session: SessionId,
    pub rev: u64,
    pub updated_ms: UnixMs,
    pub ledger: Ledger,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerPatch {
    #[serde(default)]
    pub goal: Option<String>,
    #[serde(default)]
    pub phase: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default)]
    pub add_decisions: Vec<String>,
    #[serde(default)]
    pub add_questions: Vec<String>,
    #[serde(default)]
    pub resolve_questions: Vec<u32>,
    #[serde(default)]
    pub files: Option<Vec<String>>,
    #[serde(default)]
    pub add_tried: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LedgerLimits;

impl LedgerLimits {
    pub const GOAL: usize = 300;
    pub const PHASE: usize = 40;
    pub const REASON: usize = 200;
    pub const NEXT: usize = 300;
    pub const ITEM: usize = 200;
    pub const DECISIONS: usize = 30;
    pub const QUESTIONS: usize = 20;
    pub const FILES: usize = 30;
    pub const TRIED: usize = 20;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LedgerError {
    #[error("a phase change needs a reason")]
    PhaseNeedsReason,
    #[error("no open question #{0}")]
    QuestionNotFound(u32),
    #[error("{field} is at most {max} characters")]
    TooLong { field: &'static str, max: usize },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "seed", rename_all = "snake_case")]
pub enum SeedKind {
    Handoff { from: SessionId, title: String },
    Fork { from: SessionId },
    Compact { epoch_turn: u32 },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ledger_patch_fields_may_be_left_out() {
        let patch: LedgerPatch =
            serde_json::from_str(r#"{"goal":"ship N0"}"#).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            patch,
            LedgerPatch {
                goal: Some("ship N0".into()),
                ..LedgerPatch::default()
            }
        );
        let ledger: Ledger = serde_json::from_str(r#"{"goal":"g","phase":"p","next":"n"}"#)
            .unwrap_or_else(|err| panic!("{err}"));
        assert!(ledger.decisions.is_empty() && ledger.phase_reason.is_none());
    }
}
