//! SqliteStore on real files under CARGO_TARGET_TMPDIR.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use forge_core::{EventSeq, NewEvent, ProjectId, Topic};
use forge_store::{SqliteStore, Store, StoreError};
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
    assert_eq!(store.schema_version().expect("ver"), 1);
    drop(store);
    let health = SqliteStore::inspect(&path).expect("inspect");
    assert_eq!(health.journal_mode, "wal");
    assert!(health.exists && health.quick_check_ok);
    assert_eq!((health.schema_version, health.supported), (1, 1));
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
            supported: 1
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
fn schema_v1_tables_and_indexes() {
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
        ("index", "sessions_project"),
        ("table", "events"),
        ("table", "projects"),
        ("table", "sessions"),
    ]
    .iter()
    .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
    .collect();
    assert_eq!(got, want);
}
