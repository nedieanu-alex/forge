//! Ordered schema migrations tracked in `PRAGMA user_version`.

use rusqlite::Connection;

use crate::StoreError;

/// One schema step. `version` values are 1, 2, 3 ... with no gaps.
#[derive(Debug, Clone, Copy)]
pub struct Migration {
    /// The `user_version` after this step has applied.
    pub version: u32,
    pub name: &'static str,
    pub sql: &'static str,
}

/// Every migration this build knows, oldest first.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "init",
        sql: include_str!("../migrations/0001_init.sql"),
    },
    Migration {
        version: 2,
        name: "agentic",
        sql: include_str!("../migrations/0002_agentic.sql"),
    },
    Migration {
        version: 3,
        name: "hydra",
        sql: include_str!("../migrations/0003_hydra.sql"),
    },
    Migration {
        version: 4,
        name: "acp",
        sql: include_str!("../migrations/0004_acp.sql"),
    },
    Migration {
        version: 5,
        name: "sessions_settings",
        sql: include_str!("../migrations/0005_sessions_settings.sql"),
    },
    Migration {
        version: 6,
        name: "settings_tombstones",
        sql: include_str!("../migrations/0006_settings_tombstones.sql"),
    },
];

/// The highest version in `migrations` (0 when empty).
pub fn latest_version(migrations: &[Migration]) -> u32 {
    migrations.last().map_or(0, |m| m.version)
}

pub fn current_version(conn: &Connection) -> Result<u32, StoreError> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// Apply every migration newer than the database, each in its own transaction.
///
/// Returns the resulting version. A database newer than `migrations` is refused
/// with [`StoreError::TooNew`] and left untouched.
pub fn migrate(conn: &mut Connection, migrations: &[Migration]) -> Result<u32, StoreError> {
    let supported = latest_version(migrations);
    let found = current_version(conn)?;
    if found > supported {
        return Err(StoreError::TooNew { found, supported });
    }
    for m in migrations.iter().filter(|m| m.version > found) {
        apply(conn, m).map_err(|source| StoreError::Migration {
            version: m.version,
            source,
        })?;
    }
    current_version(conn)
}

fn apply(conn: &mut Connection, m: &Migration) -> Result<(), rusqlite::Error> {
    let tx = conn.transaction()?;
    tx.execute_batch(m.sql)?;
    // `user_version` takes no bound parameters; `version` is a u32, so this is safe.
    tx.execute_batch(&format!("PRAGMA user_version = {}", m.version))?;
    tx.commit()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEPS: &[Migration] = &[
        Migration {
            version: 1,
            name: "a",
            sql: "CREATE TABLE a (x INTEGER);",
        },
        Migration {
            version: 2,
            name: "b",
            sql: "CREATE TABLE b (y INTEGER);",
        },
    ];

    fn mem() -> Connection {
        Connection::open_in_memory().expect("open")
    }

    fn has_table(conn: &Connection, name: &str) -> bool {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [name],
            |r| r.get(0),
        )
        .expect("query")
    }

    #[test]
    fn migrate_v6_keeps_v5_settings_visible_and_uncleared() {
        let mut c = mem();
        migrate(&mut c, &MIGRATIONS[..5]).expect("v5");
        c.execute_batch(
            "INSERT INTO settings (project_id, key, value_json, rev, updated_ms, updated_by) \
             VALUES (0, 'k', '1', 3, 1, 'user');",
        )
        .expect("seed");
        assert_eq!(migrate(&mut c, MIGRATIONS).expect("v6"), 6);
        let cleared: i64 = c
            .query_row("SELECT cleared FROM settings WHERE key = 'k'", [], |r| {
                r.get(0)
            })
            .expect("row");
        assert_eq!(cleared, 0);
    }

    #[test]
    fn migrate_fresh_db_reaches_latest() {
        let mut c = mem();
        assert_eq!(migrate(&mut c, MIGRATIONS).expect("migrate"), 6);
        assert!(has_table(&c, "events") && has_table(&c, "projects"));
    }

    #[test]
    fn migrate_v2_backfills_existing_session_activity() {
        let mut c = mem();
        migrate(&mut c, &MIGRATIONS[..1]).expect("v1");
        c.execute_batch(
            "INSERT INTO projects (id, root, name, created_at_ms) VALUES (1, 'p', 'p', 900);
             INSERT INTO sessions (id, project_id, title, created_at_ms) VALUES (1, 1, 's', 1000);",
        )
        .expect("v1 rows");
        assert_eq!(migrate(&mut c, MIGRATIONS).expect("v4"), 6);
        let (last_active, settings): (i64, String) = c
            .query_row(
                "SELECT last_active_ms, settings_json FROM sessions WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("session row");
        assert_eq!(last_active, 1_000);
        assert_eq!(settings, "{}");
        assert!(
            serde_json::from_str::<forge_core::agent::SessionSettings>(&settings).is_ok(),
            "migrated default settings must deserialize"
        );
    }

    #[test]
    fn migrate_is_idempotent_on_reopen() {
        let mut c = mem();
        migrate(&mut c, MIGRATIONS).expect("first");
        assert_eq!(migrate(&mut c, MIGRATIONS).expect("second"), 6);
    }

    #[test]
    fn migrate_applies_synthetic_steps_in_order() {
        let mut c = mem();
        assert_eq!(migrate(&mut c, STEPS).expect("migrate"), 2);
        assert!(has_table(&c, "a") && has_table(&c, "b"));
    }

    #[test]
    fn migrate_upgrades_from_each_prior_version() {
        let mut c = mem();
        migrate(&mut c, &STEPS[..1]).expect("v1");
        assert_eq!(current_version(&c).expect("ver"), 1);
        assert!(!has_table(&c, "b"));
        assert_eq!(migrate(&mut c, STEPS).expect("v2"), 2);
        assert!(has_table(&c, "b"));
    }

    #[test]
    fn migrate_failure_rolls_back_and_keeps_version() {
        let bad = [
            STEPS[0],
            Migration {
                version: 2,
                name: "bad",
                sql: "CREATE TABLE c (z INTEGER); THIS IS NOT SQL;",
            },
        ];
        let mut c = mem();
        let err = migrate(&mut c, &bad).expect_err("must fail");
        assert!(matches!(err, StoreError::Migration { version: 2, .. }));
        assert_eq!(current_version(&c).expect("ver"), 1);
        assert!(!has_table(&c, "c"));
    }

    #[test]
    fn migrate_refuses_newer_db() {
        let mut c = mem();
        c.execute_batch("PRAGMA user_version = 99").expect("set");
        let err = migrate(&mut c, MIGRATIONS).expect_err("too new");
        assert!(matches!(
            err,
            StoreError::TooNew {
                found: 99,
                supported: 6
            }
        ));
        assert!(!has_table(&c, "events"));
    }
}
