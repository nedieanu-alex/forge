//! Storage behind a `Store` trait; v1 is SQLite (WAL, migrations).

pub mod migrate;
pub mod sqlite;

pub use migrate::{MIGRATIONS, Migration, migrate};
pub use sqlite::{SqliteStore, StoreHealth};

use std::path::{Path, PathBuf};

use forge_core::acp::AgentId;
use forge_core::agent::{SessionPatch, SessionRow, StartTurn, TurnCompletion, TurnId, TurnRow};
use forge_core::engine::{EngineKind, ResumeToken};
use forge_core::hydra::{HeadId, HeadPatch, HeadRecord, NewHead, NewNotice, Notice, NoticeId};
use forge_core::{
    Event, EventSeq, NewEvent, Project, ProjectId, Session, SessionId, Topic, UnixMs,
};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// A migration step failed; its transaction was rolled back.
    #[error("migration to version {version} failed: {source}")]
    Migration {
        version: u32,
        #[source]
        source: rusqlite::Error,
    },
    #[error("database schema {found} is newer than this build supports ({supported})")]
    TooNew { found: u32, supported: u32 },
    #[error("{0} not found")]
    NotFound(&'static str),
    #[error("path is not valid UTF-8: {0}")]
    NonUtf8Path(PathBuf),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid stored value: {0}")]
    InvalidData(String),
    #[error("store lock poisoned")]
    Poisoned,
}

pub trait Store: Send + Sync + 'static {
    fn schema_version(&self) -> Result<u32, StoreError>;
    /// Append an event; the returned event carries its sequence number.
    fn append_event(&self, event: &NewEvent, at_ms: UnixMs) -> Result<Event, StoreError>;
    /// Events with `seq > after`, oldest first, at most `limit`, optionally one topic.
    fn events_after(
        &self,
        after: Option<EventSeq>,
        topic: Option<&Topic>,
        limit: usize,
    ) -> Result<Vec<Event>, StoreError>;
    fn last_event_seq(&self) -> Result<Option<EventSeq>, StoreError>;
    /// Insert the project or return the existing one with the same root.
    fn upsert_project(&self, root: &Path, name: &str) -> Result<Project, StoreError>;
    /// All projects, oldest first.
    fn projects(&self) -> Result<Vec<Project>, StoreError>;
    fn create_session(&self, project: ProjectId, title: &str) -> Result<Session, StoreError>;
    /// The sessions of a project, oldest first.
    fn sessions(&self, project: ProjectId) -> Result<Vec<Session>, StoreError>;
    fn session_row(&self, session: SessionId) -> Result<SessionRow, StoreError>;
    /// The session rows of a project, oldest first.
    fn session_rows(&self, project: ProjectId) -> Result<Vec<SessionRow>, StoreError>;
    /// Start a turn and assign its per-session number.
    fn begin_turn(&self, start: &StartTurn, started_ms: UnixMs) -> Result<TurnRow, StoreError>;
    fn end_turn(&self, turn: TurnId, completion: &TurnCompletion) -> Result<TurnRow, StoreError>;
    /// Turns of a session, oldest first.
    fn turns(&self, session: SessionId) -> Result<Vec<TurnRow>, StoreError>;
    /// Every turn without a terminal row, oldest first.
    fn open_turns(&self) -> Result<Vec<TurnRow>, StoreError>;
    fn last_resume_token(
        &self,
        session: SessionId,
        engine: EngineKind,
        agent: Option<&AgentId>,
    ) -> Result<Option<ResumeToken>, StoreError>;
    fn update_session(
        &self,
        session: SessionId,
        patch: &SessionPatch,
    ) -> Result<SessionRow, StoreError>;
    /// Delete a session and rows owned by it.
    fn delete_session(&self, session: SessionId) -> Result<(), StoreError>;
    fn create_head(&self, head: &NewHead) -> Result<HeadRecord, StoreError>;
    /// Heads belonging to one lead, oldest first.
    fn heads(&self, lead: SessionId) -> Result<Vec<HeadRecord>, StoreError>;
    fn head(&self, head: HeadId) -> Result<HeadRecord, StoreError>;
    fn update_head(&self, head: HeadId, patch: &HeadPatch) -> Result<HeadRecord, StoreError>;
    fn add_notice(&self, notice: &NewNotice) -> Result<Notice, StoreError>;
    /// Undelivered notices of one lead, oldest first.
    fn undelivered_notices(&self, lead: SessionId) -> Result<Vec<Notice>, StoreError>;
    /// Mark notices delivered. Missing ids are ignored so delivery is idempotent.
    fn mark_delivered(&self, ids: &[NoticeId], delivered_ms: UnixMs) -> Result<(), StoreError>;
    fn kv_get(&self, key: &str) -> Result<Option<String>, StoreError>;
    fn kv_set(&self, key: &str, value: &str) -> Result<(), StoreError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_is_object_safe() {
        fn takes(_: &dyn Store) {}
        let _ = takes;
    }

    #[test]
    fn too_new_message_names_both_versions() {
        let msg = StoreError::TooNew {
            found: 9,
            supported: 2,
        }
        .to_string();
        assert!(msg.contains('9') && msg.contains('2'));
    }
}
