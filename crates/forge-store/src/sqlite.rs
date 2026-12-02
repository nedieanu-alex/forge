//! SQLite implementation of [`Store`].

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use forge_core::{
    Event, EventSeq, NewEvent, Project, ProjectId, Session, SessionId, Topic, UnixMs, now_ms,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use crate::migrate::{MIGRATIONS, current_version, latest_version, migrate};
use crate::{Store, StoreError};

/// What `forge doctor` learns about a database without changing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreHealth {
    /// Whether the database file exists.
    pub exists: bool,
    /// Schema version in the file (0 when it does not exist).
    pub schema_version: u32,
    /// Highest version this build supports.
    pub supported: u32,
    /// The journal mode, for example `wal`.
    pub journal_mode: String,
    /// Whether `PRAGMA quick_check` returned `ok`.
    pub quick_check_ok: bool,
}

/// A [`Store`] backed by one SQLite connection behind a mutex.
#[derive(Debug)]
pub struct SqliteStore {
    conn: Mutex<Connection>,
}

fn configure(conn: &Connection) -> Result<(), StoreError> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.busy_timeout(std::time::Duration::from_millis(5000))?;
    // journal_mode returns a row, so read it back instead of executing.
    conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get::<_, String>(0))?;
    Ok(())
}

impl SqliteStore {
    /// Open (creating if needed) the database at `path`, set pragmas and migrate.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let mut conn = Connection::open(path)?;
        // temp_store=MEMORY first: SQLite must never write temp files into the OS temp folder.
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        // Refuse a newer database before touching its journal mode.
        let found = current_version(&conn)?;
        let supported = latest_version(MIGRATIONS);
        if found > supported {
            return Err(StoreError::TooNew { found, supported });
        }
        configure(&conn)?;
        migrate(&mut conn, MIGRATIONS)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Open a private in-memory database (tests, tools).
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let mut conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        configure(&conn)?;
        migrate(&mut conn, MIGRATIONS)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Read-only health check. Never creates the file and never migrates.
    pub fn inspect(path: &Path) -> Result<StoreHealth, StoreError> {
        let supported = latest_version(MIGRATIONS);
        if !path.is_file() {
            return Ok(StoreHealth {
                exists: false,
                schema_version: 0,
                supported,
                journal_mode: String::new(),
                quick_check_ok: false,
            });
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        let schema_version = current_version(&conn)?;
        let journal_mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
        let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        Ok(StoreHealth {
            exists: true,
            schema_version,
            supported,
            journal_mode,
            quick_check_ok: check == "ok",
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Connection>, StoreError> {
        self.conn.lock().map_err(|_| StoreError::Poisoned)
    }
}

fn path_text(p: &Path) -> Result<&str, StoreError> {
    p.to_str()
        .ok_or_else(|| StoreError::NonUtf8Path(p.to_path_buf()))
}

type EventRow = (i64, i64, String, String, String);

fn read_event(r: &rusqlite::Row<'_>) -> rusqlite::Result<EventRow> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
}

impl Store for SqliteStore {
    fn schema_version(&self) -> Result<u32, StoreError> {
        current_version(&*self.lock()?)
    }

    fn append_event(&self, event: &NewEvent, at_ms: UnixMs) -> Result<Event, StoreError> {
        let payload = serde_json::to_string(&event.payload)?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO events (at_ms, topic, kind, payload) VALUES (?1, ?2, ?3, ?4)",
            params![at_ms, event.topic.as_str(), event.kind, payload],
        )?;
        let seq = u64::try_from(conn.last_insert_rowid()).unwrap_or(0);
        Ok(Event {
            seq: EventSeq(seq),
            at_ms,
            topic: event.topic.clone(),
            kind: event.kind.clone(),
            payload: event.payload.clone(),
        })
    }

    fn events_after(
        &self,
        after: Option<EventSeq>,
        topic: Option<&Topic>,
        limit: usize,
    ) -> Result<Vec<Event>, StoreError> {
        let after = i64::try_from(after.map_or(0, |s| s.0)).unwrap_or(i64::MAX);
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let conn = self.lock()?;
        let mut stmt = conn.prepare_cached(
            "SELECT seq, at_ms, topic, kind, payload FROM events \
             WHERE seq > ?1 AND (?2 IS NULL OR topic = ?2) ORDER BY seq LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![after, topic.map(Topic::as_str), limit], read_event)?;
        let mut out = Vec::new();
        for row in rows {
            let (seq, at_ms, topic, kind, payload) = row?;
            out.push(Event {
                seq: EventSeq(u64::try_from(seq).unwrap_or(0)),
                at_ms,
                topic: Topic::new(topic),
                kind,
                payload: serde_json::from_str(&payload)?,
            });
        }
        Ok(out)
    }

    fn last_event_seq(&self) -> Result<Option<EventSeq>, StoreError> {
        let conn = self.lock()?;
        let max: Option<i64> = conn.query_row("SELECT MAX(seq) FROM events", [], |r| r.get(0))?;
        Ok(max.and_then(|m| u64::try_from(m).ok()).map(EventSeq))
    }

    fn upsert_project(&self, root: &Path, name: &str) -> Result<Project, StoreError> {
        let root_text = path_text(root)?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT OR IGNORE INTO projects (root, name, created_at_ms) VALUES (?1, ?2, ?3)",
            params![root_text, name, now_ms()],
        )?;
        let (id, name, created): (i64, String, i64) = conn
            .query_row(
                "SELECT id, name, created_at_ms FROM projects WHERE root = ?1",
                params![root_text],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or(StoreError::NotFound("project"))?;
        Ok(Project {
            id: ProjectId(id),
            root: root.to_path_buf(),
            name,
            created_at_ms: created,
        })
    }

    fn projects(&self) -> Result<Vec<Project>, StoreError> {
        let conn = self.lock()?;
        let mut stmt =
            conn.prepare_cached("SELECT id, root, name, created_at_ms FROM projects ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok(Project {
                id: ProjectId(r.get(0)?),
                root: PathBuf::from(r.get::<_, String>(1)?),
                name: r.get(2)?,
                created_at_ms: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    fn create_session(&self, project: ProjectId, title: &str) -> Result<Session, StoreError> {
        let created = now_ms();
        let conn = self.lock()?;
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1)",
            params![project.0],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(StoreError::NotFound("project"));
        }
        conn.execute(
            "INSERT INTO sessions (project_id, title, created_at_ms) VALUES (?1, ?2, ?3)",
            params![project.0, title, created],
        )?;
        Ok(Session {
            id: SessionId(conn.last_insert_rowid()),
            project,
            title: title.to_owned(),
            created_at_ms: created,
        })
    }

    fn sessions(&self, project: ProjectId) -> Result<Vec<Session>, StoreError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare_cached(
            "SELECT id, title, created_at_ms FROM sessions WHERE project_id = ?1 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![project.0], |r| {
            Ok(Session {
                id: SessionId(r.get(0)?),
                project,
                title: r.get(1)?,
                created_at_ms: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}
