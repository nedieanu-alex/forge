//! SqliteStore on real files under CARGO_TARGET_TMPDIR.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use forge_core::acp::{AcpSelection, AgentId};
use forge_core::agent::{
    AgentMode, EffortLevel, ModelId, SessionPatch, SessionSettings, SessionStatus, StartTurn,
    TurnCompletion,
};
use forge_core::engine::{EngineKind, ResumeToken, TokenUsage, TurnEnd};
use forge_core::hydra::{EngineSpec, HeadPatch, HeadSlug, NewHead, NewNotice, NoticeKind, RoleId};
use forge_core::{EventSeq, NewEvent, ProjectId, Topic};
use forge_store::{MIGRATIONS, SqliteStore, Store, StoreError, migrate};
use rusqlite::Connection;

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("forge-store")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn ev(topic: &Topic, kind: &str) -> NewEvent {
    NewEvent {
        topic: topic.clone(),
        kind: kind.to_owned(),
        payload: serde_json::json!({"k": kind}),
    }
}

#[test]
fn open_sets_wal_fk_and_memory_temp() {
    let dir = scratch("pragmas");
    let path = dir.join("forge.db");
    let store = SqliteStore::open(&path).expect("open");
    assert_eq!(store.schema_version().expect("ver"), 6);
    drop(store);
    let health = SqliteStore::inspect(&path).expect("inspect");
    assert_eq!(health.journal_mode, "wal");
    assert!(health.exists && health.quick_check_ok);
    assert_eq!((health.schema_version, health.supported), (6, 6));
}

#[test]
fn reopen_keeps_data() {
    let dir = scratch("reopen");
    let path = dir.join("forge.db");
    let store = SqliteStore::open(&path).expect("open");
    store.upsert_project(&dir, "p").expect("project");
    drop(store);
    let store = SqliteStore::open(&path).expect("reopen");
    assert_eq!(store.projects().expect("projects").len(), 1);
}

#[test]
fn open_refuses_newer_db_and_leaves_it_alone() {
    let dir = scratch("newer");
    let path = dir.join("forge.db");
    Connection::open(&path)
        .expect("raw")
        .execute_batch("PRAGMA user_version = 42")
        .expect("set");
    let err = SqliteStore::open(&path).expect_err("too new");
    assert!(matches!(
        err,
        StoreError::TooNew {
            found: 42,
            supported: 6
        }
    ));
    let health = SqliteStore::inspect(&path).expect("inspect");
    assert_eq!(health.schema_version, 42);
    assert_ne!(health.journal_mode, "wal");
}

#[test]
fn inspect_never_creates_or_migrates() {
    let dir = scratch("inspect");
    let missing = dir.join("nope.db");
    let health = SqliteStore::inspect(&missing).expect("inspect");
    assert!(!health.exists);
    assert!(!missing.exists());

    let old = dir.join("old.db");
    Connection::open(&old).expect("raw");
    let health = SqliteStore::inspect(&old).expect("inspect");
    assert_eq!(health.schema_version, 0);
}

#[test]
fn events_append_after_topic_limit() {
    let store = SqliteStore::open_in_memory().expect("open");
    assert_eq!(store.last_event_seq().expect("last"), None);
    let a = Topic::daemon();
    let b = Topic::project(ProjectId(1));
    let e1 = store.append_event(&ev(&a, "one"), 10).expect("e1");
    let e2 = store.append_event(&ev(&b, "two"), 20).expect("e2");
    let e3 = store.append_event(&ev(&a, "three"), 30).expect("e3");
    assert!(e1.seq < e2.seq && e2.seq < e3.seq);
    assert_eq!(store.last_event_seq().expect("last"), Some(e3.seq));

    let all = store.events_after(None, None, 100).expect("all");
    assert_eq!(all, vec![e1.clone(), e2.clone(), e3.clone()]);
    let after = store.events_after(Some(e1.seq), None, 100).expect("after");
    assert_eq!(after, vec![e2.clone(), e3.clone()]);
    let only_a = store.events_after(None, Some(&a), 100).expect("topic");
    assert_eq!(only_a, vec![e1.clone(), e3.clone()]);
    let limited = store.events_after(None, None, 2).expect("limit");
    assert_eq!(limited.len(), 2);
    assert!(
        store
            .events_after(Some(EventSeq(999)), None, 5)
            .expect("none")
            .is_empty()
    );
}

#[test]
fn project_upsert_is_unique_on_root() {
    let store = SqliteStore::open_in_memory().expect("open");
    let a = store.upsert_project(Path::new("proj/a"), "A").expect("a");
    let again = store
        .upsert_project(Path::new("proj/a"), "Other")
        .expect("again");
    assert_eq!(a, again);
    let b = store.upsert_project(Path::new("proj/b"), "B").expect("b");
    assert_ne!(a.id, b.id);
    assert_eq!(store.projects().expect("list"), vec![a, b]);
}

#[test]
fn sessions_round_trip_and_unknown_project_is_not_found() {
    let store = SqliteStore::open_in_memory().expect("open");
    let p = store.upsert_project(Path::new("proj/a"), "A").expect("p");
    let s1 = store.create_session(p.id, "first").expect("s1");
    let s2 = store.create_session(p.id, "second").expect("s2");
    assert_eq!(store.sessions(p.id).expect("list"), vec![s1, s2]);
    let err = store.create_session(ProjectId(999), "x").expect_err("fk");
    assert!(matches!(err, StoreError::NotFound("project")));
}

#[test]
fn session_fk_cascades_on_project_delete() {
    let dir = scratch("cascade");
    let path = dir.join("forge.db");
    let store = SqliteStore::open(&path).expect("open");
    let p = store.upsert_project(&dir, "p").expect("p");
    store.create_session(p.id, "s").expect("s");
    drop(store);
    let conn = Connection::open(&path).expect("raw");
    conn.pragma_update(None, "foreign_keys", "ON").expect("fk");
    conn.execute("DELETE FROM projects", []).expect("delete");
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
        .expect("count");
    assert_eq!(n, 0);
}

#[test]
fn schema_v2_tables_and_indexes() {
    let dir = scratch("schema");
    let path = dir.join("forge.db");
    drop(SqliteStore::open(&path).expect("open"));
    let conn = Connection::open(&path).expect("raw");
    let mut stmt = conn
        .prepare("SELECT type, name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type, name")
        .expect("prep");
    let got: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("q")
        .collect::<Result<_, _>>()
        .expect("rows");
    let want: Vec<(String, String)> = [
        ("index", "events_topic_seq"),
        ("index", "head_notices_lead_undelivered"),
        ("index", "heads_lead"),
        ("index", "session_links_from"),
        ("index", "session_links_to"),
        ("index", "sessions_project"),
        ("index", "turns_session"),
        ("table", "events"),
        ("table", "head_notices"),
        ("table", "heads"),
        ("table", "kv"),
        ("table", "projects"),
        ("table", "session_ledgers"),
        ("table", "session_links"),
        ("table", "session_seeds"),
        ("table", "sessions"),
        ("table", "settings"),
        ("table", "settings_counter"),
        ("table", "turns"),
    ]
    .iter()
    .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
    .collect();
    assert_eq!(got, want);
}

fn start_turn(session: forge_core::SessionId) -> StartTurn {
    StartTurn {
        session,
        prompt: "answer without editing".to_owned(),
        mode: AgentMode::Ask,
        engine: EngineKind::Claude,
        model: Some(ModelId::try_from("haiku").expect("model")),
        effort: Some(EffortLevel::try_from("low").expect("effort")),
        attachments: Vec::new(),
        approves_plan: None,
        acp: None,
    }
}

#[test]
fn migrate_v2_adds_turns_and_kv() {
    let dir = scratch("migrate-v2");
    let path = dir.join("forge.db");
    drop(SqliteStore::open(&path).expect("open"));
    let conn = Connection::open(&path).expect("raw");

    for table in ["turns", "kv"] {
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                [table],
                |r| r.get(0),
            )
            .expect("table query");
        assert!(exists, "{table} missing");
    }
    for column in ["last_active_ms", "settings_json"] {
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name = ?1)",
                [column],
                |r| r.get(0),
            )
            .expect("column query");
        assert!(exists, "sessions.{column} missing");
    }

    let store = SqliteStore::open(&path).expect("reopen");
    assert_eq!(store.schema_version().expect("version"), 6);
    assert_eq!(store.kv_get("setup.done").expect("missing"), None);
    store.kv_set("setup.done", "yes").expect("set");
    assert_eq!(
        store.kv_get("setup.done").expect("get"),
        Some("yes".to_owned())
    );
    store.kv_set("setup.done", "done").expect("upsert");
    assert_eq!(
        store.kv_get("setup.done").expect("upserted"),
        Some("done".to_owned())
    );
}

#[test]
fn store_turn_roundtrip_and_resume_token() {
    let store = SqliteStore::open_in_memory().expect("open");
    let project = store
        .upsert_project(Path::new("proj/turns"), "turns")
        .expect("p");
    let session = store.create_session(project.id, "turns").expect("s");
    let start = start_turn(session.id);

    let running = store.begin_turn(&start, 1_000).expect("begin");
    assert_eq!(running.n, 1);
    assert_eq!(running.mode, AgentMode::Ask);
    assert_eq!(running.model.as_ref().map(ModelId::as_str), Some("haiku"));
    assert!(running.ended_ms.is_none() && running.outcome.is_none());
    let row = store.session_row(session.id).expect("running row");
    assert_eq!(row.status, SessionStatus::Running);
    assert_eq!(row.last_active_ms, 1_000);

    let second = store.begin_turn(&start, 1_100).expect("second");
    assert_eq!(second.n, 2);

    let completion = TurnCompletion {
        outcome: TurnEnd::Completed { exit_code: Some(0) },
        usage: TokenUsage {
            input_tokens: Some(1_200),
            output_tokens: Some(340),
            cache_read_tokens: Some(99),
            cache_write_tokens: None,
            cost_usd_micros: Some(3_100),
        },
        resume_token: Some(ResumeToken::new("resume-token")),
        checkpoint_ref: Some("refs/forge/checkpoints/1".to_owned()),
        ended_ms: 2_000,
    };
    let ended = store.end_turn(second.id, &completion).expect("end");
    assert_eq!(ended.ended_ms, Some(2_000));
    assert_eq!(ended.outcome, Some(completion.outcome));
    assert_eq!(ended.input_tokens, Some(1_200));
    assert_eq!(ended.output_tokens, Some(340));
    assert_eq!(ended.cost_usd_micros, Some(3_100));
    assert_eq!(
        ended.resume_token.as_ref().map(ResumeToken::as_str),
        Some("resume-token")
    );
    assert_eq!(
        ended.checkpoint_ref.as_deref(),
        Some("refs/forge/checkpoints/1")
    );
    assert_eq!(store.turns(session.id).expect("turns").len(), 2);
    assert_eq!(
        store
            .last_resume_token(session.id, EngineKind::Claude, None)
            .expect("token")
            .as_ref()
            .map(ResumeToken::as_str),
        Some("resume-token")
    );
    assert_eq!(
        store
            .last_resume_token(session.id, EngineKind::Codex, None)
            .expect("other engine"),
        None
    );
    let row = store.session_row(session.id).expect("ended row");
    assert_eq!(row.status, SessionStatus::Running);
    assert_eq!(row.checkpoint, Some(2));
    assert_eq!(row.last_active_ms, 2_000);
}

#[test]
fn completed_plan_turn_marks_session_plan_waiting_until_newer_turn() {
    let store = SqliteStore::open_in_memory().expect("open");
    let project = store
        .upsert_project(Path::new("proj/plan"), "plan")
        .expect("p");
    let session = store.create_session(project.id, "plan").expect("s");
    let mut start = start_turn(session.id);
    start.mode = AgentMode::Plan;
    let turn = store.begin_turn(&start, 1_000).expect("begin plan");
    let completion = TurnCompletion {
        outcome: TurnEnd::Completed { exit_code: Some(0) },
        usage: TokenUsage::default(),
        resume_token: None,
        checkpoint_ref: None,
        ended_ms: 2_000,
    };
    store.end_turn(turn.id, &completion).expect("end plan");
    assert_eq!(
        store.session_row(session.id).expect("plan row").status,
        SessionStatus::PlanWaiting
    );

    start.mode = AgentMode::Ask;
    let answer = store.begin_turn(&start, 3_000).expect("begin ask");
    assert_eq!(
        store.session_row(session.id).expect("running row").status,
        SessionStatus::Running
    );
    store
        .end_turn(
            answer.id,
            &TurnCompletion {
                ended_ms: 4_000,
                ..completion
            },
        )
        .expect("end ask");
    assert_eq!(
        store.session_row(session.id).expect("idle row").status,
        SessionStatus::Idle
    );
}

#[test]
fn session_patch_and_delete_round_trip() {
    let store = SqliteStore::open_in_memory().expect("open");
    let project = store
        .upsert_project(Path::new("proj/patch"), "patch")
        .expect("p");
    let session = store.create_session(project.id, "before").expect("s");
    let settings = SessionSettings {
        mode: AgentMode::Ask,
        ask_model: Some(ModelId::try_from("haiku").expect("model")),
        ..SessionSettings::default()
    };

    let updated = store
        .update_session(
            session.id,
            &SessionPatch {
                title: Some("after".to_owned()),
                settings: Some(settings.clone()),
            },
        )
        .expect("patch");
    assert_eq!(updated.session.title, "after");
    assert_eq!(updated.settings, settings);
    assert_eq!(store.session_rows(project.id).expect("rows"), vec![updated]);

    store.delete_session(session.id).expect("delete");
    assert!(store.session_rows(project.id).expect("rows").is_empty());
    assert!(matches!(
        store.session_row(session.id).expect_err("deleted"),
        StoreError::NotFound("session")
    ));
}

fn head_input(lead: forge_core::SessionId, session: forge_core::SessionId) -> NewHead {
    NewHead {
        lead,
        session,
        slug: HeadSlug::try_from("h1-test-head").expect("slug"),
        role: RoleId::try_from("worker").expect("role"),
        spec: EngineSpec {
            engine: EngineKind::Codex,
            model: Some(ModelId::try_from("gpt-5.5").expect("model")),
            effort: Some(EffortLevel::try_from("medium").expect("effort")),
            agent: None,
        },
        branch: Some("forge/head/h1-test-head".to_owned()),
        base_oid: Some("abc123".to_owned()),
        created_ms: 1_000,
    }
}

#[test]
fn migrate_v3_adds_heads_and_notices() {
    let dir = scratch("schema-v3");
    let path = dir.join("forge.db");
    drop(SqliteStore::open(&path).expect("open"));
    let conn = Connection::open(&path).expect("raw");
    for table in ["heads", "head_notices"] {
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                [table],
                |r| r.get(0),
            )
            .expect("table query");
        assert!(exists, "{table} missing");
    }
    let version: u32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .expect("version");
    assert_eq!(version, 6);
}

#[test]
fn list_sessions_hides_head_sessions() {
    let store = SqliteStore::open_in_memory().expect("open");
    let project = store
        .upsert_project(Path::new("proj/hydra"), "hydra")
        .expect("project");
    let lead = store.create_session(project.id, "lead").expect("lead");
    let head_session = store
        .create_session(project.id, "head")
        .expect("head session");
    let ordinary = store
        .create_session(project.id, "ordinary")
        .expect("ordinary");

    let new_head = head_input(lead.id, head_session.id);
    let head = store.create_head(&new_head).expect("create head");
    assert_eq!(head.lead, lead.id);
    assert_eq!(head.session, head_session.id);
    assert_eq!(head.spec.engine, EngineKind::Codex);

    let visible: Vec<_> = store
        .sessions(project.id)
        .expect("sessions")
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(visible, vec![lead.id, ordinary.id]);
    let rows_visible: Vec<_> = store
        .session_rows(project.id)
        .expect("rows")
        .into_iter()
        .map(|row| row.session.id)
        .collect();
    assert_eq!(rows_visible, vec![lead.id, ordinary.id]);

    let patched = store
        .update_head(
            head.id,
            &HeadPatch {
                pending_message: Some(Some("continue".to_owned())),
                ..HeadPatch::default()
            },
        )
        .expect("patch head");
    assert_eq!(patched.pending_message.as_deref(), Some("continue"));
    let cleared = store
        .update_head(
            head.id,
            &HeadPatch {
                pending_message: Some(None),
                merged_tip: Some("def456".to_owned()),
                ..HeadPatch::default()
            },
        )
        .expect("clear pending");
    assert_eq!(cleared.pending_message, None);
    assert_eq!(cleared.merged_tip.as_deref(), Some("def456"));

    let notice = store
        .add_notice(&NewNotice {
            lead: lead.id,
            head: head.id,
            kind: NoticeKind::Done,
            text: "Head finished".to_owned(),
            created_ms: 2_000,
        })
        .expect("notice");
    assert_eq!(
        store.undelivered_notices(lead.id).expect("undelivered"),
        vec![notice.clone()]
    );
    store
        .mark_delivered(&[notice.id], 3_000)
        .expect("mark delivered");
    assert!(
        store
            .undelivered_notices(lead.id)
            .expect("delivered")
            .is_empty()
    );
}

fn agent(id: &str) -> AgentId {
    AgentId::try_from(id).expect("agent id")
}

fn finish(store: &SqliteStore, turn: forge_core::agent::TurnId, token: &str, at: i64) {
    store
        .end_turn(
            turn,
            &TurnCompletion {
                outcome: TurnEnd::Completed { exit_code: None },
                usage: TokenUsage::default(),
                resume_token: Some(ResumeToken::new(token)),
                checkpoint_ref: None,
                ended_ms: at,
            },
        )
        .expect("end turn");
}

#[test]
fn resume_token_is_kept_per_agent() {
    let store = SqliteStore::open_in_memory().expect("open");
    let project = store
        .upsert_project(Path::new("proj/acp"), "acp")
        .expect("p");
    let session = store.create_session(project.id, "acp").expect("s");
    let acp_turn = |id: &str| StartTurn {
        engine: EngineKind::Acp,
        acp: Some(AcpSelection::new(agent(id))),
        ..start_turn(session.id)
    };

    let opencode = store.begin_turn(&acp_turn("opencode"), 1_000).expect("oc");
    assert_eq!(opencode.agent, Some(agent("opencode")));
    finish(&store, opencode.id, "oc-1", 1_100);
    let devin = store.begin_turn(&acp_turn("devin"), 1_200).expect("devin");
    finish(&store, devin.id, "dv-1", 1_300);
    let claude = store
        .begin_turn(&start_turn(session.id), 1_400)
        .expect("cl");
    finish(&store, claude.id, "cl-1", 1_500);

    let token = |engine, id: Option<&str>| {
        let id = id.map(agent);
        store
            .last_resume_token(session.id, engine, id.as_ref())
            .expect("token")
            .map(|t| t.as_str().to_owned())
    };
    assert_eq!(
        token(EngineKind::Acp, Some("opencode")).as_deref(),
        Some("oc-1")
    );
    assert_eq!(
        token(EngineKind::Acp, Some("devin")).as_deref(),
        Some("dv-1")
    );
    assert_eq!(token(EngineKind::Acp, Some("cursor")), None);
    assert_eq!(token(EngineKind::Acp, None), None);
    assert_eq!(token(EngineKind::Claude, None).as_deref(), Some("cl-1"));
    assert_eq!(token(EngineKind::Claude, Some("opencode")), None);

    let agents: Vec<Option<AgentId>> = store
        .turns(session.id)
        .expect("turns")
        .into_iter()
        .map(|t| t.agent)
        .collect();
    assert_eq!(
        agents,
        vec![Some(agent("opencode")), Some(agent("devin")), None]
    );
}

#[test]
fn migration_moves_opencode_sessions_and_turns_to_acp() {
    let dir = scratch("migrate-v4-acp");
    let path = dir.join("forge.db");
    let mut conn = Connection::open(&path).expect("raw");
    assert_eq!(migrate(&mut conn, &MIGRATIONS[..3]).expect("v3"), 3);
    conn.execute_batch(
        r#"INSERT INTO projects (id, root, name, created_at_ms) VALUES (1, 'p', 'p', 1);
           INSERT INTO sessions (id, project_id, title, created_at_ms, last_active_ms, settings_json) VALUES
             (1, 1, 'oc', 1, 1, '{"engine":"opencode","model":"opencode-go/gpt-6-luna","effort":null,"mode":"plan","ask_model":null,"idle_timeout_s":null,"pair":null}'),
             (2, 1, 'cu', 1, 1, '{"engine":"cursor_agent","model":null,"effort":null,"mode":"build","ask_model":null,"idle_timeout_s":null,"pair":null}'),
             (3, 1, 'cl', 1, 1, '{"engine":"claude","model":"opus","effort":"high","mode":"build","ask_model":null,"idle_timeout_s":null,"pair":null}'),
             (4, 1, 'df', 1, 1, '{}');
           INSERT INTO turns (session_id, n, mode, engine, model, started_ms, ended_ms, outcome, resume_token) VALUES
             (1, 1, 'plan', 'opencode', 'opencode-go/gpt-6-luna', 10, 20, '{"end":"completed","exit_code":0}', 'ses_oc'),
             (2, 1, 'build', 'cursor_agent', NULL, 10, 20, '{"end":"completed","exit_code":0}', 'ses_cu'),
             (3, 1, 'build', 'claude', 'opus', 10, 20, '{"end":"completed","exit_code":0}', 'ses_cl');
           INSERT INTO heads (lead_session_id, session_id, slug, role, engine, created_ms) VALUES
             (3, 4, 'h1-oc', 'worker', 'opencode', 30);"#,
    )
    .expect("v3 rows");
    drop(conn);

    let store = SqliteStore::open(&path).expect("open migrates");
    assert_eq!(store.schema_version().expect("version"), 6);

    let oc = store
        .session_row(forge_core::SessionId(1))
        .expect("oc")
        .settings;
    assert_eq!(oc.engine, EngineKind::Acp);
    assert_eq!(oc.acp, Some(AcpSelection::new(agent("opencode"))));
    assert_eq!(
        oc.model.as_ref().map(ModelId::as_str),
        Some("opencode-go/gpt-6-luna")
    );
    assert_eq!(oc.mode, AgentMode::Plan);
    let cu = store
        .session_row(forge_core::SessionId(2))
        .expect("cu")
        .settings;
    assert_eq!(
        (cu.engine, cu.agent()),
        (EngineKind::Acp, Some(&agent("cursor")))
    );
    let cl = store
        .session_row(forge_core::SessionId(3))
        .expect("cl")
        .settings;
    assert_eq!((cl.engine, cl.acp), (EngineKind::Claude, None));
    let df = store
        .session_row(forge_core::SessionId(4))
        .expect("df")
        .settings;
    assert_eq!(df, SessionSettings::default());

    let turn = |id| {
        store
            .turns(forge_core::SessionId(id))
            .expect("turns")
            .remove(0)
    };
    let oc_turn = turn(1);
    assert_eq!(
        (oc_turn.engine, oc_turn.agent),
        (EngineKind::Acp, Some(agent("opencode")))
    );
    let cu_turn = turn(2);
    assert_eq!(
        (cu_turn.engine, cu_turn.agent),
        (EngineKind::Acp, Some(agent("cursor")))
    );
    let cl_turn = turn(3);
    assert_eq!((cl_turn.engine, cl_turn.agent), (EngineKind::Claude, None));
    assert_eq!(
        store
            .last_resume_token(
                forge_core::SessionId(1),
                EngineKind::Acp,
                Some(&agent("opencode"))
            )
            .expect("token")
            .as_ref()
            .map(ResumeToken::as_str),
        Some("ses_oc")
    );

    let head = store
        .heads(forge_core::SessionId(3))
        .expect("heads")
        .remove(0);
    assert_eq!(head.spec.engine, EngineKind::Acp);
    assert_eq!(head.spec.agent, Some(agent("opencode")));
}

fn seeded() -> (SqliteStore, forge_core::SessionId, forge_core::SessionId) {
    let store = SqliteStore::open_in_memory().expect("open");
    let project = store
        .upsert_project(Path::new("proj/v5"), "v5")
        .expect("project");
    let a = store.create_session(project.id, "a").expect("a");
    let b = store.create_session(project.id, "b").expect("b");
    (store, a.id, b.id)
}

fn table_rows(table: &str, path: &Path) -> i64 {
    let conn = Connection::open(path).expect("raw open");
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .expect("count")
}

#[test]
fn migrates_v4_to_v5_and_keeps_rows() {
    let dir = scratch("migrate-v5");
    let path = dir.join("forge.db");
    let mut conn = Connection::open(&path).expect("raw");
    migrate(&mut conn, &MIGRATIONS[..4]).expect("v4");
    conn.execute_batch(
        "INSERT INTO projects (id, root, name, created_at_ms) VALUES (1, 'p', 'p', 900);
         INSERT INTO sessions (id, project_id, title, created_at_ms) VALUES (1, 1, 's', 1000);
         INSERT INTO kv (key, value) VALUES ('k', 'v');",
    )
    .expect("rows");
    drop(conn);

    let store = SqliteStore::open(&path).expect("open migrates");
    assert_eq!(store.schema_version().expect("version"), 6);
    assert_eq!(store.kv_get("k").expect("kv").as_deref(), Some("v"));
    let session = forge_core::SessionId(1);
    assert_eq!(store.context_epoch(session).expect("epoch"), 0);
    assert_eq!(store.ledger(session).expect("ledger"), None);
    assert!(store.settings_rows(ProjectId(1)).expect("rows").is_empty());
}

#[test]
fn ledger_put_checks_rev_and_reports_current() {
    let (store, a, _) = seeded();
    assert_eq!(
        store.put_ledger(a, None, "{\"v\":1}", 10).expect("put"),
        Ok(1)
    );
    assert_eq!(store.put_ledger(a, None, "{}", 11).expect("dup"), Err(1));
    assert_eq!(
        store.put_ledger(a, Some(7), "{}", 12).expect("stale"),
        Err(1)
    );
    assert_eq!(
        store.put_ledger(a, Some(1), "{\"v\":2}", 13).expect("ok"),
        Ok(2)
    );
    assert_eq!(
        store.ledger(a).expect("ledger"),
        Some((2, "{\"v\":2}".to_owned(), 13))
    );
}

#[test]
fn ledger_links_seeds_cascade_with_the_session() {
    let dir = scratch("cascade-v5");
    let path = dir.join("forge.db");
    let store = SqliteStore::open(&path).expect("open");
    let project = store
        .upsert_project(Path::new("proj/cascade"), "c")
        .expect("project");
    let a = store.create_session(project.id, "a").expect("a").id;
    let b = store.create_session(project.id, "b").expect("b").id;
    store
        .put_ledger(a, None, "{}", 1)
        .expect("ledger")
        .expect("rev");
    store.add_session_link(a, b, "handoff", 2).expect("link");
    store
        .set_seed(a, "seed", true, Some("go"), 3)
        .expect("seed");
    assert_eq!(
        store.session_links(b).expect("links"),
        vec![(a, b, "handoff".to_owned(), 2)]
    );

    store.delete_session(a).expect("delete");
    assert_eq!(table_rows("session_ledgers", &path), 0);
    assert_eq!(table_rows("session_links", &path), 0);
    assert_eq!(table_rows("session_seeds", &path), 0);
    assert!(store.session_links(b).expect("links").is_empty());
}

#[test]
fn take_seed_returns_once() {
    let (store, a, _) = seeded();
    assert_eq!(store.take_seed(a).expect("none"), None);
    store.set_seed(a, "one", false, None, 1).expect("set");
    store
        .set_seed(a, "two", true, Some("then"), 2)
        .expect("replace");
    let expected = Some(("two".to_owned(), true, Some("then".to_owned())));
    assert_eq!(store.peek_seed(a).expect("peek"), expected);
    assert_eq!(store.take_seed(a).expect("take"), expected);
    assert_eq!(store.take_seed(a).expect("again"), None);
    assert_eq!(store.peek_seed(a).expect("peek"), None);
}

#[test]
fn resume_token_ignores_turns_before_the_epoch() {
    let (store, a, _) = seeded();
    let first = store.begin_turn(&start_turn(a), 1_000).expect("t1");
    finish(&store, first.id, "old", 1_100);
    let token = || {
        store
            .last_resume_token(a, EngineKind::Claude, None)
            .expect("token")
            .map(|t| t.as_str().to_owned())
    };
    assert_eq!(token().as_deref(), Some("old"));

    let fresh = store.begin_turn(&start_turn(a), 1_200).expect("t2");
    store.set_context_epoch(a, fresh.n).expect("epoch");
    assert_eq!(store.context_epoch(a).expect("epoch"), fresh.n);
    assert_eq!(token(), None);

    finish(&store, fresh.id, "new", 1_300);
    assert_eq!(token().as_deref(), Some("new"));
}

#[test]
fn turn_context_round_trips() {
    let (store, a, _) = seeded();
    let t1 = store.begin_turn(&start_turn(a), 1_000).expect("t1");
    let t2 = store.begin_turn(&start_turn(a), 1_100).expect("t2");
    store.set_turn_context(t2.id, 123_456).expect("set");
    assert_eq!(
        store.turn_contexts(a).expect("contexts"),
        vec![(t1.n, None), (t2.n, Some(123_456))]
    );
    assert!(matches!(
        store.set_turn_context(forge_core::agent::TurnId(999), 1),
        Err(StoreError::NotFound("turn"))
    ));
}

#[test]
fn settings_app_and_project_layers_share_one_rev_counter() {
    let (store, _, _) = seeded();
    let (old, rev) = store
        .put_setting(0, "ui.density", Some("\"compact\""), None, "user", 1)
        .expect("app")
        .expect("ok");
    assert_eq!((old, rev), (None, 1));
    let (_, rev) = store
        .put_setting(1, "ui.density", Some("\"roomy\""), None, "session:3", 2)
        .expect("project")
        .expect("ok");
    assert_eq!(rev, 2);
    store
        .put_setting(99, "other", Some("1"), None, "user", 3)
        .expect("other")
        .expect("ok");

    assert_eq!(
        store.settings_rows(ProjectId(1)).expect("rows"),
        vec![
            (0, "ui.density".to_owned(), "\"compact\"".to_owned(), 1),
            (1, "ui.density".to_owned(), "\"roomy\"".to_owned(), 2),
        ]
    );
}

#[test]
fn put_setting_clear_and_stale() {
    let (store, _, _) = seeded();
    store
        .put_setting(1, "k", Some("1"), None, "user", 1)
        .expect("put")
        .expect("ok");
    assert_eq!(
        store
            .put_setting(1, "k", Some("2"), Some(5), "user", 2)
            .expect("stale"),
        Err(1)
    );
    assert_eq!(
        store
            .put_setting(1, "k", Some("3"), Some(1), "user", 3)
            .expect("checked"),
        Ok((Some("1".to_owned()), 2))
    );
    let (old, _) = store
        .put_setting(1, "k", None, Some(2), "user", 4)
        .expect("clear")
        .expect("ok");
    assert_eq!(old.as_deref(), Some("3"));
    assert!(store.settings_rows(ProjectId(1)).expect("rows").is_empty());
}

#[test]
fn settings_rev_never_goes_down_or_repeats_after_a_clear() {
    let (store, _, _) = seeded();
    let put = |layer: i64, key: &str, value: Option<&str>| {
        store
            .put_setting(layer, key, value, None, "user", 1)
            .expect("put")
            .expect("ok")
            .1
    };
    let a = put(1, "a", Some("1"));
    let b = put(1, "b", Some("1"));
    assert_eq!(store.settings_rev().expect("rev"), b);
    let cleared = put(1, "b", None);
    assert!(cleared > b);
    assert!(store.settings_rev().expect("rev") > b);
    let c = put(1, "c", Some("1"));
    assert!(c > cleared && c > a && c > b);
    assert_eq!(
        store
            .put_setting(1, "b", Some("2"), Some(0), "user", 2)
            .expect("cleared key is not rev 0"),
        Err(cleared)
    );
    assert_eq!(
        store
            .put_setting(1, "b", Some("2"), Some(cleared), "user", 3)
            .expect("current rev")
            .map(|(old, rev)| (old, rev > c)),
        Ok((None, true))
    );
}

#[test]
fn a_clear_makes_an_older_view_stale_and_stays_hidden() {
    let (store, _, _) = seeded();
    store
        .put_setting(1, "k", Some("1"), None, "user", 1)
        .expect("put")
        .expect("ok");
    let seen = store.settings_rev().expect("rev");
    let (_, cleared) = store
        .put_setting(1, "k", None, None, "other", 2)
        .expect("clear")
        .expect("ok");
    assert_eq!(store.setting_rev(1, "k").expect("rev"), cleared);
    assert!(store.settings_rows(ProjectId(1)).expect("rows").is_empty());
    assert_eq!(store.setting_rev(1, "never").expect("rev"), 0);
    let current = store.setting_rev(1, "k").expect("rev");
    assert!(current > seen);
    assert_eq!(
        store
            .put_setting(1, "k", Some("2"), Some(seen), "agent", 3)
            .expect("stale"),
        Err(cleared)
    );
    let (old, _) = store
        .put_setting(1, "k", Some("2"), Some(current), "agent", 4)
        .expect("fresh")
        .expect("ok");
    assert_eq!(old, None);
    assert_eq!(store.settings_rows(ProjectId(1)).expect("rows").len(), 1);
}

#[test]
fn deleting_a_session_removes_its_context_window_row() {
    let (store, a, b) = seeded();
    store
        .kv_set(&format!("context.window.{}", a.0), "200000")
        .expect("a");
    store
        .kv_set(&format!("context.window.{}", b.0), "100000")
        .expect("b");
    store.delete_session(a).expect("delete");
    assert_eq!(
        store
            .kv_get(&format!("context.window.{}", a.0))
            .expect("get"),
        None
    );
    assert_eq!(
        store
            .kv_get(&format!("context.window.{}", b.0))
            .expect("get")
            .as_deref(),
        Some("100000")
    );
}

#[test]
fn head_by_session_finds_the_head() {
    let (store, lead, head_session) = seeded();
    assert!(store.head_by_session(head_session).expect("none").is_none());
    let head = store
        .create_head(&head_input(lead, head_session))
        .expect("head");
    let found = store
        .head_by_session(head_session)
        .expect("find")
        .expect("some");
    assert_eq!(found.id, head.id);
    assert!(store.head_by_session(lead).expect("lead").is_none());
}
