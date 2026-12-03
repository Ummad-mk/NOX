//! Forward-only SQL migrations `migrations/NNNN_name.sql`, applied in a transaction at open.
//! `schema_meta.schema_version` integer. (NOX spec 2.7.)

use crate::error::{Result, StoreError};
use rusqlite::Connection;

pub const SCHEMA_VERSION: i64 = 1;

/// Embedded migration files (also committed under `migrations/`).
pub const MIGRATION_0001: &str = include_str!("../../../migrations/0001_init.sql");

pub fn migration_files() -> Vec<(i64, &'static str, &'static str)> {
    // (version, name, sql)
    vec![(1, "init", MIGRATION_0001)]
}

fn current_version(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT value FROM schema_meta WHERE key='schema_version'",
        [],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|s| s.parse::<i64>().ok())
    .unwrap_or(0)
}

/// Apply any pending migrations. Each in a transaction. `schema_meta` created first.
pub fn migrate(conn: &mut Connection) -> Result<i64> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
    )
    .map_err(StoreError::Sqlite)?;
    let have = current_version(conn);
    let mut applied = have;
    for (version, _name, sql) in migration_files() {
        if version <= have {
            continue;
        }
        let tx = conn.transaction().map_err(StoreError::Sqlite)?;
        tx.execute_batch(sql)
            .map_err(|e| StoreError::Migration(format!("migration {version}: {e}")))?;
        tx.execute(
            "INSERT INTO schema_meta(key,value) VALUES('schema_version', ?1)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [version.to_string()],
        )
        .map_err(StoreError::Sqlite)?;
        tx.execute(
            "INSERT INTO schema_meta(key,value) VALUES('created_at', ?1) ON CONFLICT(key) DO NOTHING",
            [crate::timeutil::now_rfc3339_ms()],
        )
        .map_err(StoreError::Sqlite)?;
        tx.commit().map_err(StoreError::Sqlite)?;
        applied = version;
    }
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_applies_and_is_idempotent() {
        let mut c = Connection::open_in_memory().unwrap();
        assert_eq!(migrate(&mut c).unwrap(), 1);
        // re-run: no-op
        assert_eq!(migrate(&mut c).unwrap(), 1);
        // tables exist
        c.execute_batch("SELECT seq FROM events; SELECT hash FROM artifacts;")
            .unwrap();
    }

    #[test]
    fn schema_version_is_recorded() {
        let mut c = Connection::open_in_memory().unwrap();
        migrate(&mut c).unwrap();
        let v: String = c
            .query_row(
                "SELECT value FROM schema_meta WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(v, "1");
    }
}
