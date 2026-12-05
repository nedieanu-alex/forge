use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub mod acp;
pub mod agent;
pub mod browser;
pub mod engine;
pub mod hydra;
pub mod index;
pub mod ipc;
pub mod ipc_browser;
pub mod ipc_editor;
pub mod ipc_index;
pub mod ipc_repo;
pub mod ipc_session;
pub mod ipc_settings;
pub mod ipc_term;
pub mod ledger;
pub mod settings;
pub mod surface;
pub mod title;
pub mod ui_drive;

/// Milliseconds since the Unix epoch.
pub type UnixMs = i64;

/// The current time as [`UnixMs`]. A clock before 1970 reads as 0.
pub fn now_ms() -> UnixMs {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProjectId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(pub i64);

/// Position of an event in the global event log; strictly increasing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EventSeq(pub u64);

/// What an event is about, for example `daemon`, `project:3` or `session:7`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Topic(String);

impl Topic {
    pub fn new(s: impl Into<String>) -> Self {
        Topic(s.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn daemon() -> Self {
        Topic::new("daemon")
    }

    pub fn project(id: ProjectId) -> Self {
        Topic(format!("project:{}", id.0))
    }

    pub fn session(id: SessionId) -> Self {
        Topic(format!("session:{}", id.0))
    }

    pub fn heads(id: SessionId) -> Self {
        Topic(format!("heads:{}", id.0))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    /// Absolute project folder.
    pub root: PathBuf,
    pub name: String,
    pub created_at_ms: UnixMs,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub id: SessionId,
    pub project: ProjectId,
    pub title: String,
    pub created_at_ms: UnixMs,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewEvent {
    pub topic: Topic,
    /// Event kind, for example `ping`.
    pub kind: String,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub seq: EventSeq,
    pub at_ms: UnixMs,
    pub topic: Topic,
    pub kind: String,
    pub payload: serde_json::Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_serialize_as_plain_numbers() {
        assert_eq!(
            serde_json::to_string(&ProjectId(3)).unwrap_or_default(),
            "3"
        );
        assert_eq!(serde_json::to_string(&EventSeq(9)).unwrap_or_default(), "9");
    }

    #[test]
    fn topics_are_stable_strings() {
        assert_eq!(Topic::daemon().as_str(), "daemon");
        assert_eq!(Topic::project(ProjectId(4)).as_str(), "project:4");
        assert_eq!(Topic::session(SessionId(8)).as_str(), "session:8");
        assert_eq!(
            serde_json::to_string(&Topic::new("x")).unwrap_or_default(),
            "\"x\""
        );
    }

    #[test]
    fn seq_orders_numerically() {
        assert!(EventSeq(2) < EventSeq(10));
    }

    #[test]
    fn now_is_after_2020() {
        assert!(now_ms() > 1_577_836_800_000);
    }
}
