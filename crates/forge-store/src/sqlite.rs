use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use forge_core::acp::AgentId;
use forge_core::agent::{
    AgentMode, EffortLevel, ModelId, SessionPatch, SessionRow, SessionSettings, SessionStatus,
    StartTurn, TurnCompletion, TurnId, TurnRow,
};
use forge_core::engine::{EngineKind, ResumeToken, TurnEnd};
use forge_core::hydra::{
    EngineSpec, HeadId, HeadPatch, HeadRecord, HeadSlug, NewHead, NewNotice, Notice, NoticeId,
    RoleId,
};
use forge_core::{
    Event, EventSeq, NewEvent, Project, ProjectId, Session, SessionId, Topic, UnixMs, now_ms,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use crate::migrate::{MIGRATIONS, current_version, latest_version, migrate};
use crate::{LedgerRow, SeedRow, SessionLinkRow, SettingRow, Store, StoreError};

/// What `forge doctor` learns about a database without changing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreHealth {
    pub exists: bool,
    /// Schema version in the file (0 when it does not exist).
    pub schema_version: u32,
    pub supported: u32,
    pub journal_mode: String,
    pub quick_check_ok: bool,
}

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
        // D36: temp_store=MEMORY is set first.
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

type TurnSqlRow = (
    i64,
    i64,
    i64,
    String,
    String,
    Option<String>,
    Option<String>,
    i64,
    Option<i64>,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<String>,
    Option<String>,
);

fn invalid_data(field: &str) -> StoreError {
    StoreError::InvalidData(field.to_owned())
}

fn to_i64(value: u64, field: &str) -> Result<i64, StoreError> {
    i64::try_from(value).map_err(|_| invalid_data(field))
}

fn to_u64(value: i64, field: &str) -> Result<u64, StoreError> {
    u64::try_from(value).map_err(|_| invalid_data(field))
}

fn parse_json<T: serde::de::DeserializeOwned>(text: &str, field: &str) -> Result<T, StoreError> {
    serde_json::from_str(text).map_err(|_| invalid_data(field))
}

fn enum_text<T: serde::Serialize>(value: &T, field: &str) -> Result<String, StoreError> {
    match serde_json::to_value(value).map_err(|_| invalid_data(field))? {
        serde_json::Value::String(text) => Ok(text),
        _ => Err(invalid_data(field)),
    }
}

fn parse_enum_text<T: serde::de::DeserializeOwned>(
    text: &str,
    field: &str,
) -> Result<T, StoreError> {
    serde_json::from_value(serde_json::Value::String(text.to_owned()))
        .map_err(|_| invalid_data(field))
}

fn parse_model(text: Option<String>) -> Result<Option<ModelId>, StoreError> {
    text.map(|value| ModelId::try_from(value).map_err(|_| invalid_data("turns.model")))
        .transpose()
}

fn parse_effort(text: Option<String>) -> Result<Option<EffortLevel>, StoreError> {
    text.map(|value| EffortLevel::try_from(value).map_err(|_| invalid_data("turns.effort")))
        .transpose()
}

fn parse_agent(text: Option<String>, field: &str) -> Result<Option<AgentId>, StoreError> {
    text.map(|value| AgentId::try_from(value).map_err(|_| invalid_data(field)))
        .transpose()
}

fn optional_u64(value: Option<i64>, field: &str) -> Result<Option<u64>, StoreError> {
    value
        .map(|v| u64::try_from(v).map_err(|_| invalid_data(field)))
        .transpose()
}

fn sqlite_u64(value: Option<u64>, field: &str) -> Result<Option<i64>, StoreError> {
    value
        .map(|v| i64::try_from(v).map_err(|_| invalid_data(field)))
        .transpose()
}

fn turn_from_sql(row: TurnSqlRow) -> Result<TurnRow, StoreError> {
    let (
        id,
        session,
        n,
        mode,
        engine,
        model,
        effort,
        started_ms,
        ended_ms,
        outcome,
        resume_token,
        input_tokens,
        output_tokens,
        cost_usd_micros,
        checkpoint_ref,
        agent,
    ) = row;
    Ok(TurnRow {
        id: TurnId(id),
        session: SessionId(session),
        n: u32::try_from(n).map_err(|_| invalid_data("turns.n"))?,
        mode: parse_enum_text(&mode, "turns.mode")?,
        engine: parse_enum_text(&engine, "turns.engine")?,
        model: parse_model(model)?,
        effort: parse_effort(effort)?,
        agent: parse_agent(agent, "turns.agent")?,
        started_ms,
        ended_ms,
        outcome: outcome
            .map(|text| parse_json::<TurnEnd>(&text, "turns.outcome"))
            .transpose()?,
        resume_token: resume_token.map(ResumeToken::new),
        input_tokens: optional_u64(input_tokens, "turns.input_tokens")?,
        output_tokens: optional_u64(output_tokens, "turns.output_tokens")?,
        cost_usd_micros: optional_u64(cost_usd_micros, "turns.cost_usd_micros")?,
        checkpoint_ref,
    })
}

fn read_turn_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<TurnSqlRow> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
        r.get(8)?,
        r.get(9)?,
        r.get(10)?,
        r.get(11)?,
        r.get(12)?,
        r.get(13)?,
        r.get(14)?,
        r.get(15)?,
    ))
}

const TURN_COLUMNS: &str = "id, session_id, n, mode, engine, model, effort, started_ms, \
     ended_ms, outcome, resume_token, input_tokens, output_tokens, cost_usd_micros, checkpoint_ref, \
     agent";

fn turn_row_by_id(conn: &Connection, turn: TurnId) -> Result<TurnRow, StoreError> {
    let sql = format!("SELECT {TURN_COLUMNS} FROM turns WHERE id = ?1");
    let row = conn
        .query_row(&sql, params![turn.0], read_turn_row)
        .optional()?
        .ok_or(StoreError::NotFound("turn"))?;
    turn_from_sql(row)
}

fn session_row_by_id(conn: &Connection, session: SessionId) -> Result<SessionRow, StoreError> {
    let row = conn
        .query_row(
            "SELECT id, project_id, title, created_at_ms, last_active_ms, settings_json \
             FROM sessions WHERE id = ?1",
            params![session.0],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                ))
            },
        )
        .optional()?
        .ok_or(StoreError::NotFound("session"))?;
    let (id, project, title, created_at_ms, last_active_ms, settings_json) = row;
    let running: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND ended_ms IS NULL)",
        params![id],
        |r| r.get(0),
    )?;
    let checkpoint: Option<i64> = conn.query_row(
        "SELECT MAX(n) FROM turns WHERE session_id = ?1 AND checkpoint_ref IS NOT NULL",
        params![id],
        |r| r.get(0),
    )?;
    let latest_turn: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT mode, outcome FROM turns WHERE session_id = ?1 ORDER BY n DESC LIMIT 1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let plan_waiting = latest_turn
        .map(|(mode, outcome)| {
            let mode = parse_enum_text::<AgentMode>(&mode, "turns.mode")?;
            let outcome = outcome
                .map(|text| parse_json::<TurnEnd>(&text, "turns.outcome"))
                .transpose()?;
            Ok::<bool, StoreError>(
                mode == AgentMode::Plan && matches!(outcome, Some(TurnEnd::Completed { .. })),
            )
        })
        .transpose()?
        .unwrap_or(false);
    let status = if running {
        SessionStatus::Running
    } else if plan_waiting {
        SessionStatus::PlanWaiting
    } else {
        SessionStatus::Idle
    };
    Ok(SessionRow {
        session: Session {
            id: SessionId(id),
            project: ProjectId(project),
            title,
            created_at_ms,
        },
        status,
        last_active_ms,
        checkpoint: checkpoint
            .map(|n| u32::try_from(n).map_err(|_| invalid_data("turns.n")))
            .transpose()?,
        settings: serde_json::from_str::<SessionSettings>(&settings_json)?,
    })
}

type HeadSqlRow = (
    i64,
    i64,
    i64,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    i64,
    Option<i64>,
    Option<String>,
);

fn head_from_sql(row: HeadSqlRow) -> Result<HeadRecord, StoreError> {
    let (
        id,
        lead,
        session,
        slug,
        role,
        engine,
        model,
        effort,
        branch,
        base_oid,
        merged_tip,
        pending_message,
        created_ms,
        closed_ms,
        agent,
    ) = row;
    Ok(HeadRecord {
        id: HeadId(id),
        lead: SessionId(lead),
        session: SessionId(session),
        slug: HeadSlug::try_from(slug).map_err(|_| invalid_data("heads.slug"))?,
        role: RoleId::try_from(role).map_err(|_| invalid_data("heads.role"))?,
        spec: EngineSpec {
            engine: parse_enum_text(&engine, "heads.engine")?,
            model: parse_model(model)?,
            effort: parse_effort(effort)?,
            agent: parse_agent(agent, "heads.agent")?,
        },
        branch,
        base_oid,
        merged_tip,
        pending_message,
        created_ms,
        closed_ms,
    })
}

fn read_head_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<HeadSqlRow> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
        r.get(8)?,
        r.get(9)?,
        r.get(10)?,
        r.get(11)?,
        r.get(12)?,
        r.get(13)?,
        r.get(14)?,
    ))
}

const HEAD_COLUMNS: &str = "id, lead_session_id, session_id, slug, role, engine, model, effort, branch, base_oid, merged_tip, pending_message, created_ms, closed_ms, agent";

fn head_row_by_id(conn: &Connection, head: HeadId) -> Result<HeadRecord, StoreError> {
    let sql = format!("SELECT {HEAD_COLUMNS} FROM heads WHERE id = ?1");
    let row = conn
        .query_row(&sql, params![head.0], read_head_row)
        .optional()?
        .ok_or(StoreError::NotFound("head"))?;
    head_from_sql(row)
}

type NoticeSqlRow = (i64, i64, i64, String, String, i64, Option<i64>);

fn notice_from_sql(row: NoticeSqlRow) -> Result<Notice, StoreError> {
    let (id, lead, head, kind, text, created_ms, delivered_ms) = row;
    Ok(Notice {
        id: NoticeId(id),
        lead: SessionId(lead),
        head: HeadId(head),
        kind: parse_enum_text(&kind, "head_notices.kind")?,
        text,
        created_ms,
        delivered_ms,
    })
}

fn read_notice_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<NoticeSqlRow> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
    ))
}

const NOTICE_COLUMNS: &str = "id, lead_session_id, head_id, kind, text, created_ms, delivered_ms";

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
        let settings = serde_json::to_string(&SessionSettings::default())?;
        conn.execute(
            "INSERT INTO sessions (project_id, title, created_at_ms, last_active_ms, settings_json) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![project.0, title, created, created, settings],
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
            "SELECT id, title, created_at_ms FROM sessions WHERE project_id = ?1 \n             AND id NOT IN (SELECT session_id FROM heads) ORDER BY id",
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

    fn session_row(&self, session: SessionId) -> Result<SessionRow, StoreError> {
        let conn = self.lock()?;
        session_row_by_id(&conn, session)
    }

    fn session_rows(&self, project: ProjectId) -> Result<Vec<SessionRow>, StoreError> {
        let conn = self.lock()?;
        let mut stmt =
            conn.prepare_cached(
            "SELECT id FROM sessions WHERE project_id = ?1 \n             AND id NOT IN (SELECT session_id FROM heads) ORDER BY id",
        )?;
        let ids = stmt
            .query_map(params![project.0], |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        ids.into_iter()
            .map(|id| session_row_by_id(&conn, SessionId(id)))
            .collect()
    }

    fn begin_turn(&self, start: &StartTurn, started_ms: UnixMs) -> Result<TurnRow, StoreError> {
        let mode_text = enum_text(&start.mode, "turns.mode")?;
        let engine_text = enum_text(&start.engine, "turns.engine")?;
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let session_exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ?1)",
            params![start.session.0],
            |r| r.get(0),
        )?;
        if !session_exists {
            return Err(StoreError::NotFound("session"));
        }
        let n_i64: i64 = tx.query_row(
            "SELECT COALESCE(MAX(n), 0) + 1 FROM turns WHERE session_id = ?1",
            params![start.session.0],
            |r| r.get(0),
        )?;
        let n = u32::try_from(n_i64).map_err(|_| invalid_data("turns.n"))?;
        tx.execute(
            "INSERT INTO turns (session_id, n, mode, engine, model, effort, started_ms, agent) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                start.session.0,
                n,
                mode_text,
                engine_text,
                start.model.as_ref().map(ModelId::as_str),
                start.effort.as_ref().map(EffortLevel::as_str),
                started_ms,
                start.agent().map(AgentId::as_str),
            ],
        )?;
        let id = TurnId(tx.last_insert_rowid());
        tx.execute(
            "UPDATE sessions SET last_active_ms = ?2 WHERE id = ?1",
            params![start.session.0, started_ms],
        )?;
        tx.commit()?;
        Ok(TurnRow {
            id,
            session: start.session,
            n,
            mode: start.mode,
            engine: start.engine,
            model: start.model.clone(),
            effort: start.effort.clone(),
            agent: start.agent().cloned(),
            started_ms,
            ended_ms: None,
            outcome: None,
            resume_token: None,
            input_tokens: None,
            output_tokens: None,
            cost_usd_micros: None,
            checkpoint_ref: None,
        })
    }

    fn end_turn(&self, turn: TurnId, completion: &TurnCompletion) -> Result<TurnRow, StoreError> {
        let outcome_text = serde_json::to_string(&completion.outcome)?;
        let input_tokens = sqlite_u64(completion.usage.input_tokens, "turns.input_tokens")?;
        let output_tokens = sqlite_u64(completion.usage.output_tokens, "turns.output_tokens")?;
        let cost_usd_micros =
            sqlite_u64(completion.usage.cost_usd_micros, "turns.cost_usd_micros")?;
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let updated = tx.execute(
            "UPDATE turns SET ended_ms = ?2, outcome = ?3, resume_token = ?4, \
             input_tokens = ?5, output_tokens = ?6, cost_usd_micros = ?7, checkpoint_ref = ?8 \
             WHERE id = ?1",
            params![
                turn.0,
                completion.ended_ms,
                outcome_text,
                completion.resume_token.as_ref().map(ResumeToken::as_str),
                input_tokens,
                output_tokens,
                cost_usd_micros,
                completion.checkpoint_ref,
            ],
        )?;
        if updated == 0 {
            return Err(StoreError::NotFound("turn"));
        }
        tx.execute(
            "UPDATE sessions SET last_active_ms = ?2 \
             WHERE id = (SELECT session_id FROM turns WHERE id = ?1)",
            params![turn.0, completion.ended_ms],
        )?;
        let row = turn_row_by_id(&tx, turn)?;
        tx.commit()?;
        Ok(row)
    }

    fn turns(&self, session: SessionId) -> Result<Vec<TurnRow>, StoreError> {
        let conn = self.lock()?;
        let sql = format!("SELECT {TURN_COLUMNS} FROM turns WHERE session_id = ?1 ORDER BY n");
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![session.0], read_turn_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(turn_from_sql(row?)?);
        }
        Ok(out)
    }

    fn open_turns(&self) -> Result<Vec<TurnRow>, StoreError> {
        let conn = self.lock()?;
        let sql = format!("SELECT {TURN_COLUMNS} FROM turns WHERE ended_ms IS NULL ORDER BY id");
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map([], read_turn_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(turn_from_sql(row?)?);
        }
        Ok(out)
    }

    fn last_resume_token(
        &self,
        session: SessionId,
        engine: EngineKind,
        agent: Option<&AgentId>,
    ) -> Result<Option<ResumeToken>, StoreError> {
        let engine_text = enum_text(&engine, "turns.engine")?;
        let conn = self.lock()?;
        let token: Option<String> = conn
            .query_row(
                "SELECT resume_token FROM turns \
                 WHERE session_id = ?1 AND engine = ?2 AND agent IS ?3 \
                 AND n >= (SELECT context_epoch FROM sessions WHERE id = ?1) \
                 AND resume_token IS NOT NULL ORDER BY n DESC LIMIT 1",
                params![session.0, engine_text, agent.map(AgentId::as_str)],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        Ok(token.map(ResumeToken::new))
    }

    fn update_session(
        &self,
        session: SessionId,
        patch: &SessionPatch,
    ) -> Result<SessionRow, StoreError> {
        let conn = self.lock()?;
        let current = session_row_by_id(&conn, session)?;
        let title = patch.title.clone().unwrap_or(current.session.title);
        let settings = patch.settings.clone().unwrap_or(current.settings);
        let settings_json = serde_json::to_string(&settings)?;
        let updated = conn.execute(
            "UPDATE sessions SET title = ?2, settings_json = ?3 WHERE id = ?1",
            params![session.0, title, settings_json],
        )?;
        if updated == 0 {
            return Err(StoreError::NotFound("session"));
        }
        session_row_by_id(&conn, session)
    }

    fn delete_session(&self, session: SessionId) -> Result<(), StoreError> {
        let conn = self.lock()?;
        let tx = conn.unchecked_transaction()?;
        let deleted = tx.execute("DELETE FROM sessions WHERE id = ?1", params![session.0])?;
        if deleted == 0 {
            return Err(StoreError::NotFound("session"));
        }
        tx.execute(
            "DELETE FROM kv WHERE key = ?1",
            params![format!("context.window.{}", session.0)],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn create_head(&self, head: &NewHead) -> Result<HeadRecord, StoreError> {
        let engine_text = enum_text(&head.spec.engine, "heads.engine")?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO heads (lead_session_id, session_id, slug, role, engine, model, effort, branch, base_oid, created_ms, agent) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                head.lead.0,
                head.session.0,
                head.slug.as_str(),
                head.role.as_str(),
                engine_text,
                head.spec.model.as_ref().map(ModelId::as_str),
                head.spec.effort.as_ref().map(EffortLevel::as_str),
                head.branch,
                head.base_oid,
                head.created_ms,
                head.spec.agent.as_ref().map(AgentId::as_str),
            ],
        )?;
        head_row_by_id(&conn, HeadId(conn.last_insert_rowid()))
    }

    fn heads(&self, lead: SessionId) -> Result<Vec<HeadRecord>, StoreError> {
        let conn = self.lock()?;
        let sql =
            format!("SELECT {HEAD_COLUMNS} FROM heads WHERE lead_session_id = ?1 ORDER BY id");
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![lead.0], read_head_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(head_from_sql(row?)?);
        }
        Ok(out)
    }

    fn head(&self, head: HeadId) -> Result<HeadRecord, StoreError> {
        let conn = self.lock()?;
        head_row_by_id(&conn, head)
    }

    fn update_head(&self, head: HeadId, patch: &HeadPatch) -> Result<HeadRecord, StoreError> {
        let conn = self.lock()?;
        let mut row = head_row_by_id(&conn, head)?;
        if let Some(branch) = &patch.branch {
            row.branch = Some(branch.clone());
        }
        if let Some(base_oid) = &patch.base_oid {
            row.base_oid = Some(base_oid.clone());
        }
        if let Some(merged_tip) = &patch.merged_tip {
            row.merged_tip = Some(merged_tip.clone());
        }
        if let Some(pending_message) = &patch.pending_message {
            row.pending_message = pending_message.clone();
        }
        if let Some(closed_ms) = patch.closed_ms {
            row.closed_ms = Some(closed_ms);
        }
        conn.execute(
            "UPDATE heads SET branch = ?2, base_oid = ?3, merged_tip = ?4, pending_message = ?5, closed_ms = ?6 WHERE id = ?1",
            params![
                head.0,
                row.branch,
                row.base_oid,
                row.merged_tip,
                row.pending_message,
                row.closed_ms,
            ],
        )?;
        head_row_by_id(&conn, head)
    }

    fn add_notice(&self, notice: &NewNotice) -> Result<Notice, StoreError> {
        let kind_text = enum_text(&notice.kind, "head_notices.kind")?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO head_notices (lead_session_id, head_id, kind, text, created_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                notice.lead.0,
                notice.head.0,
                kind_text,
                notice.text,
                notice.created_ms,
            ],
        )?;
        let id = NoticeId(conn.last_insert_rowid());
        let row = conn
            .query_row(
                &format!("SELECT {NOTICE_COLUMNS} FROM head_notices WHERE id = ?1"),
                params![id.0],
                read_notice_row,
            )
            .optional()?
            .ok_or(StoreError::NotFound("notice"))?;
        notice_from_sql(row)
    }

    fn undelivered_notices(&self, lead: SessionId) -> Result<Vec<Notice>, StoreError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare_cached(
            "SELECT id, lead_session_id, head_id, kind, text, created_ms, delivered_ms FROM head_notices WHERE lead_session_id = ?1 AND delivered_ms IS NULL ORDER BY id",
        )?;
        let rows = stmt.query_map(params![lead.0], read_notice_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(notice_from_sql(row?)?);
        }
        Ok(out)
    }

    fn mark_delivered(&self, ids: &[NoticeId], delivered_ms: UnixMs) -> Result<(), StoreError> {
        let conn = self.lock()?;
        for id in ids {
            conn.execute(
                "UPDATE head_notices SET delivered_ms = ?2 WHERE id = ?1 AND delivered_ms IS NULL",
                params![id.0, delivered_ms],
            )?;
        }
        Ok(())
    }

    fn kv_get(&self, key: &str) -> Result<Option<String>, StoreError> {
        let conn = self.lock()?;
        Ok(conn
            .query_row("SELECT value FROM kv WHERE key = ?1", params![key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    fn kv_set(&self, key: &str, value: &str) -> Result<(), StoreError> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO kv (key, value) VALUES (?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    fn ledger(&self, session: SessionId) -> Result<Option<LedgerRow>, StoreError> {
        let conn = self.lock()?;
        let row: Option<(i64, String, i64)> = conn
            .query_row(
                "SELECT rev, doc_json, updated_ms FROM session_ledgers WHERE session_id = ?1",
                params![session.0],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        row.map(|(rev, doc, at)| Ok((to_u64(rev, "ledger.rev")?, doc, at)))
            .transpose()
    }

    fn put_ledger(
        &self,
        session: SessionId,
        expected_rev: Option<u64>,
        doc_json: &str,
        at_ms: UnixMs,
    ) -> Result<Result<u64, u64>, StoreError> {
        let conn = self.lock()?;
        let current: Option<i64> = conn
            .query_row(
                "SELECT rev FROM session_ledgers WHERE session_id = ?1",
                params![session.0],
                |r| r.get(0),
            )
            .optional()?;
        let current = current.map(|v| to_u64(v, "ledger.rev")).transpose()?;
        if current != expected_rev {
            return Ok(Err(current.unwrap_or(0)));
        }
        let next = current.unwrap_or(0) + 1;
        conn.execute(
            "INSERT INTO session_ledgers (session_id, rev, doc_json, updated_ms) \
             VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(session_id) DO UPDATE SET \
             rev = excluded.rev, doc_json = excluded.doc_json, updated_ms = excluded.updated_ms",
            params![session.0, to_i64(next, "ledger.rev")?, doc_json, at_ms],
        )?;
        Ok(Ok(next))
    }

    fn add_session_link(
        &self,
        from: SessionId,
        to: SessionId,
        kind: &str,
        at_ms: UnixMs,
    ) -> Result<(), StoreError> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO session_links (from_session, to_session, kind, created_ms) \
             VALUES (?1, ?2, ?3, ?4)",
            params![from.0, to.0, kind, at_ms],
        )?;
        Ok(())
    }

    fn session_links(&self, session: SessionId) -> Result<Vec<SessionLinkRow>, StoreError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare_cached(
            "SELECT from_session, to_session, kind, created_ms FROM session_links \
             WHERE from_session = ?1 OR to_session = ?1 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![session.0], |r| {
            Ok((
                SessionId(r.get(0)?),
                SessionId(r.get(1)?),
                r.get(2)?,
                r.get(3)?,
            ))
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    fn set_seed(
        &self,
        session: SessionId,
        seed: &str,
        fresh: bool,
        then_prompt: Option<&str>,
        at_ms: UnixMs,
    ) -> Result<(), StoreError> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO session_seeds (session_id, seed, fresh, then_prompt, created_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT(session_id) DO UPDATE SET seed = excluded.seed, \
             fresh = excluded.fresh, then_prompt = excluded.then_prompt, \
             created_ms = excluded.created_ms",
            params![session.0, seed, fresh, then_prompt, at_ms],
        )?;
        Ok(())
    }

    fn peek_seed(&self, session: SessionId) -> Result<Option<SeedRow>, StoreError> {
        let conn = self.lock()?;
        seed_by_session(&conn, session)
    }

    fn take_seed(&self, session: SessionId) -> Result<Option<SeedRow>, StoreError> {
        let conn = self.lock()?;
        let seed = seed_by_session(&conn, session)?;
        if seed.is_some() {
            conn.execute(
                "DELETE FROM session_seeds WHERE session_id = ?1",
                params![session.0],
            )?;
        }
        Ok(seed)
    }

    fn context_epoch(&self, session: SessionId) -> Result<u32, StoreError> {
        let conn = self.lock()?;
        let epoch: i64 = conn
            .query_row(
                "SELECT context_epoch FROM sessions WHERE id = ?1",
                params![session.0],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(StoreError::NotFound("session"))?;
        u32::try_from(epoch).map_err(|_| invalid_data("sessions.context_epoch"))
    }

    fn set_context_epoch(&self, session: SessionId, n: u32) -> Result<(), StoreError> {
        let conn = self.lock()?;
        let updated = conn.execute(
            "UPDATE sessions SET context_epoch = ?2 WHERE id = ?1",
            params![session.0, n],
        )?;
        if updated == 0 {
            return Err(StoreError::NotFound("session"));
        }
        Ok(())
    }

    fn set_turn_context(&self, turn: TurnId, tokens: u64) -> Result<(), StoreError> {
        let conn = self.lock()?;
        let updated = conn.execute(
            "UPDATE turns SET context_tokens = ?2 WHERE id = ?1",
            params![turn.0, to_i64(tokens, "turns.context_tokens")?],
        )?;
        if updated == 0 {
            return Err(StoreError::NotFound("turn"));
        }
        Ok(())
    }

    fn turn_contexts(&self, session: SessionId) -> Result<Vec<(u32, Option<u64>)>, StoreError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare_cached(
            "SELECT n, context_tokens FROM turns WHERE session_id = ?1 ORDER BY n",
        )?;
        let rows = stmt.query_map(params![session.0], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (n, tokens) = row?;
            out.push((
                u32::try_from(n).map_err(|_| invalid_data("turns.n"))?,
                tokens
                    .map(|t| to_u64(t, "turns.context_tokens"))
                    .transpose()?,
            ));
        }
        Ok(out)
    }

    fn settings_rows(&self, project: ProjectId) -> Result<Vec<SettingRow>, StoreError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare_cached(
            "SELECT project_id, key, value_json, rev FROM settings \
             WHERE project_id IN (0, ?1) AND cleared = 0 ORDER BY project_id, key",
        )?;
        let rows = stmt.query_map(params![project.0], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (layer, key, value, rev) = row?;
            out.push((layer, key, value, to_u64(rev, "settings.rev")?));
        }
        Ok(out)
    }

    fn settings_rev(&self) -> Result<u64, StoreError> {
        let conn = self.lock()?;
        let rev: i64 =
            conn.query_row("SELECT rev FROM settings_counter WHERE id = 1", [], |r| {
                r.get(0)
            })?;
        to_u64(rev, "settings.rev")
    }

    fn setting_rev(&self, layer_project: i64, key: &str) -> Result<u64, StoreError> {
        let conn = self.lock()?;
        let rev: Option<i64> = conn
            .query_row(
                "SELECT rev FROM settings WHERE project_id = ?1 AND key = ?2",
                params![layer_project, key],
                |r| r.get(0),
            )
            .optional()?;
        rev.map_or(Ok(0), |rev| to_u64(rev, "settings.rev"))
    }

    fn put_setting(
        &self,
        layer_project: i64,
        key: &str,
        value_json: Option<&str>,
        expected_rev: Option<u64>,
        by: &str,
        at_ms: UnixMs,
    ) -> Result<Result<(Option<String>, u64), u64>, StoreError> {
        let conn = self.lock()?;
        let existing: Option<(String, i64, bool)> = conn
            .query_row(
                "SELECT value_json, rev, cleared FROM settings WHERE project_id = ?1 AND key = ?2",
                params![layer_project, key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let current = match &existing {
            Some((_, rev, _)) => to_u64(*rev, "settings.rev")?,
            None => 0,
        };
        if let Some(expected) = expected_rev
            && expected != current
        {
            return Ok(Err(current));
        }
        let tx = conn.unchecked_transaction()?;
        let next: i64 = tx.query_row(
            "UPDATE settings_counter SET rev = rev + 1 WHERE id = 1 RETURNING rev",
            [],
            |r| r.get(0),
        )?;
        let next = to_u64(next, "settings.rev")?;
        match value_json {
            Some(value) => {
                tx.execute(
                    "INSERT INTO settings (project_id, key, value_json, rev, updated_ms, updated_by, cleared) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0) \
                     ON CONFLICT(project_id, key) DO UPDATE SET value_json = excluded.value_json, \
                     rev = excluded.rev, updated_ms = excluded.updated_ms, \
                     updated_by = excluded.updated_by, cleared = 0",
                    params![
                        layer_project,
                        key,
                        value,
                        to_i64(next, "settings.rev")?,
                        at_ms,
                        by
                    ],
                )?;
            }
            None => {
                tx.execute(
                    "INSERT INTO settings (project_id, key, value_json, rev, updated_ms, updated_by, cleared) \
                     VALUES (?1, ?2, 'null', ?3, ?4, ?5, 1) \
                     ON CONFLICT(project_id, key) DO UPDATE SET value_json = 'null', \
                     rev = excluded.rev, updated_ms = excluded.updated_ms, \
                     updated_by = excluded.updated_by, cleared = 1",
                    params![layer_project, key, to_i64(next, "settings.rev")?, at_ms, by],
                )?;
            }
        }
        tx.commit()?;
        Ok(Ok((
            existing.and_then(|(value, _, cleared)| (!cleared).then_some(value)),
            next,
        )))
    }

    fn head_by_session(&self, session: SessionId) -> Result<Option<HeadRecord>, StoreError> {
        let conn = self.lock()?;
        let sql = format!("SELECT {HEAD_COLUMNS} FROM heads WHERE session_id = ?1");
        conn.query_row(&sql, params![session.0], read_head_row)
            .optional()?
            .map(head_from_sql)
            .transpose()
    }
}

fn seed_by_session(conn: &Connection, session: SessionId) -> Result<Option<SeedRow>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT seed, fresh, then_prompt FROM session_seeds WHERE session_id = ?1",
            params![session.0],
            |r| Ok((r.get(0)?, r.get::<_, bool>(1)?, r.get(2)?)),
        )
        .optional()?)
}
