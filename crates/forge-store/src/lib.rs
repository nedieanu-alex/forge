//! Storage behind a `Store` trait; v1 is SQLite (WAL, migrations).

pub mod migrate;
pub mod sqlite;

pub use migrate::{MIGRATIONS, Migration, migrate};
pub use sqlite::{SqliteStore, StoreHealth};

use std::path::{Path, PathBuf};

use forge_core::agent::{SessionPatch, SessionRow, StartTurn, TurnCompletion, TurnId, TurnRow};
use forge_core::engine::{EngineKind, ResumeToken};
use forge_core::hydra::{HeadId, HeadPatch, HeadRecord, NewHead, NewNotice, Notice, NoticeId};
use forge_core::{
    Event, EventSeq, NewEvent, Project, ProjectId, Session, SessionId, Topic, UnixMs,
};

/// Errors from a [`Store`].
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// A SQLite call failed.
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// A migration step failed; its transaction was rolled back.
    #[error("migration to version {version} failed: {source}")]
    Migration {
        /// The version that failed to apply.
        version: u32,
        /// The SQLite error.
        #[source]
        source: rusqlite::Error,
    },
    /// The database was written by a newer Forge.
    #[error("database schema {found} is newer than this build supports ({supported})")]
    TooNew {
        /// Schema version in the file.
        found: u32,
        /// Highest version this build knows.
        supported: u32,
    },
    /// A row that was asked for does not exist.
    #[error("{0} not found")]
    NotFound(&'static str),
    /// A path could not be stored as text.
    #[error("path is not valid UTF-8: {0}")]
    NonUtf8Path(PathBuf),
    /// A JSON column could not be read or written.
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    /// A stored value violates the domain type it belongs to.
    #[error("invalid stored value: {0}")]
    InvalidData(String),
    /// A store lock was poisoned by a panic.
    #[error("store lock poisoned")]
    Poisoned,
}

/// Everything the daemon and UI persist. Implemented by `SqliteStore`.
pub trait Store: Send + Sync + 'static {
    /// The schema version of the open database.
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
    /// The newest event seq, if any event exists.
    fn last_event_seq(&self) -> Result<Option<EventSeq>, StoreError>;
    /// Insert the project or return the existing one with the same root.
    fn upsert_project(&self, root: &Path, name: &str) -> Result<Project, StoreError>;
    /// All projects, oldest first.
    fn projects(&self) -> Result<Vec<Project>, StoreError>;
    /// Create a session in a project.
    fn create_session(&self, project: ProjectId, title: &str) -> Result<Session, StoreError>;
    /// The sessions of a project, oldest first.
    fn sessions(&self, project: ProjectId) -> Result<Vec<Session>, StoreError>;
    /// One session with its sidebar state and settings.
    fn session_row(&self, session: SessionId) -> Result<SessionRow, StoreError>;
    /// The session rows of a project, oldest first.
    fn session_rows(&self, project: ProjectId) -> Result<Vec<SessionRow>, StoreError>;
    /// Start a turn and assign its per-session number.
    fn begin_turn(&self, start: &StartTurn, started_ms: UnixMs) -> Result<TurnRow, StoreError>;
    /// Record a turn's terminal state and return the updated row.
    fn end_turn(&self, turn: TurnId, completion: &TurnCompletion) -> Result<TurnRow, StoreError>;
    /// Turns of a session, oldest first.
    fn turns(&self, session: SessionId) -> Result<Vec<TurnRow>, StoreError>;
    /// Every turn without a terminal row, oldest first.
    fn open_turns(&self) -> Result<Vec<TurnRow>, StoreError>;
    /// The newest resume token for one engine in one session.
    fn last_resume_token(
        &self,
        session: SessionId,
        engine: EngineKind,
    ) -> Result<Option<ResumeToken>, StoreError>;
    /// Update a session title or settings and return its row.
    fn update_session(
        &self,
        session: SessionId,
        patch: &SessionPatch,
    ) -> Result<SessionRow, StoreError>;
    /// Delete a session and rows owned by it.
    fn delete_session(&self, session: SessionId) -> Result<(), StoreError>;
    /// Insert one head row.
    fn create_head(&self, head: &NewHead) -> Result<HeadRecord, StoreError>;
    /// Heads belonging to one lead, oldest first.
    fn heads(&self, lead: SessionId) -> Result<Vec<HeadRecord>, StoreError>;
    /// One head by id.
    fn head(&self, head: HeadId) -> Result<HeadRecord, StoreError>;
    /// Apply a partial head update and return the row.
    fn update_head(&self, head: HeadId, patch: &HeadPatch) -> Result<HeadRecord, StoreError>;
    /// Insert one durable notice for a lead.
    fn add_notice(&self, notice: &NewNotice) -> Result<Notice, StoreError>;
    /// Undelivered notices of one lead, oldest first.
    fn undelivered_notices(&self, lead: SessionId) -> Result<Vec<Notice>, StoreError>;
    /// Mark notices delivered. Missing ids are ignored so delivery is idempotent.
    fn mark_delivered(&self, ids: &[NoticeId], delivered_ms: UnixMs) -> Result<(), StoreError>;
    /// Read a key from the small key/value table.
    fn kv_get(&self, key: &str) -> Result<Option<String>, StoreError>;
    /// Write a key in the small key/value table.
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
