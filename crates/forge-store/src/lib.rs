//! Storage behind a `Store` trait; v1 is SQLite (WAL, migrations).

pub mod migrate;
pub mod sqlite;

pub use migrate::{MIGRATIONS, Migration, migrate};
pub use sqlite::{SqliteStore, StoreHealth};

use std::path::{Path, PathBuf};

use forge_core::{Event, EventSeq, NewEvent, Project, ProjectId, Session, Topic, UnixMs};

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
            supported: 1,
        }
        .to_string();
        assert!(msg.contains('9') && msg.contains('1'));
    }
}
