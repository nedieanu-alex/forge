//! Domain types (Project, Session, Turn, Head, Pair, Workflow), IDs, events, errors.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub mod agent;
pub mod browser;
pub mod engine;
pub mod hydra;
pub mod index;
pub mod ipc;
pub mod ipc_browser;
pub mod ipc_index;
pub mod ipc_repo;
pub mod ipc_term;

/// Milliseconds since the Unix epoch.
pub type UnixMs = i64;

/// The current time as [`UnixMs`]. A clock before 1970 reads as 0.
pub fn now_ms() -> UnixMs {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Id of a project (a row id in the store).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProjectId(pub i64);

/// Id of a session (a row id in the store).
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
    /// A topic from any string.
    pub fn new(s: impl Into<String>) -> Self {
        Topic(s.into())
    }

    /// The topic text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The daemon's own topic.
    pub fn daemon() -> Self {
        Topic::new("daemon")
    }

    /// The topic of one project.
    pub fn project(id: ProjectId) -> Self {
        Topic(format!("project:{}", id.0))
    }

    /// The topic of one session.
    pub fn session(id: SessionId) -> Self {
        Topic(format!("session:{}", id.0))
    }

    /// The heads topic of one lead session.
    pub fn heads(id: SessionId) -> Self {
        Topic(format!("heads:{}", id.0))
    }
}

/// A project folder Forge knows about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// Store id.
    pub id: ProjectId,
    /// Absolute project folder.
    pub root: PathBuf,
    /// Display name.
    pub name: String,
    /// When the project was first recorded.
    pub created_at_ms: UnixMs,
}

/// A conversation inside a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// Store id.
    pub id: SessionId,
    /// The owning project.
    pub project: ProjectId,
    /// Display title.
    pub title: String,
    /// When the session was created.
    pub created_at_ms: UnixMs,
}

/// An event before it has a sequence number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewEvent {
    /// What the event is about.
    pub topic: Topic,
    /// Event kind, for example `ping`.
    pub kind: String,
    /// Free-form JSON body.
    pub payload: serde_json::Value,
}

/// A stored event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// Position in the event log.
    pub seq: EventSeq,
    /// When the event was appended.
    pub at_ms: UnixMs,
    /// What the event is about.
    pub topic: Topic,
    /// Event kind.
    pub kind: String,
    /// Free-form JSON body.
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
