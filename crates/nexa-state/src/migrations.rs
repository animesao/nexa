//! Versioned schema migrations.
//!
//! Migrations are embedded from `migrations/` and applied in one transaction per version.
//! The recorded version lives in `schema_migrations`. A database whose version exceeds
//! [`LATEST_SCHEMA`] is refused rather than partially written, so an older `nexa` cannot
//! corrupt a newer store.

use rusqlite::Connection;

use crate::error::StateError;

/// Migrations, in order; index + 1 is the schema version they produce.
pub const MIGRATIONS: &[(&str, &str)] = &[
    (
        "0001_initial",
        include_str!("../migrations/0001_initial.sql"),
    ),
    (
        "0002_item_outcomes",
        include_str!("../migrations/0002_item_outcomes.sql"),
    ),
    (
        "0003_repository_trust",
        include_str!("../migrations/0003_repository_trust.sql"),
    ),
    (
        "0004_publish_operation",
        include_str!("../migrations/0004_publish_operation.sql"),
    ),
];

/// Highest schema version this build understands.
pub const LATEST_SCHEMA: i64 = MIGRATIONS.len() as i64;

/// Read the current schema version (0 for an empty database).
///
/// # Errors
/// Returns [`StateError::Database`] if the bookkeeping table cannot be created or queried.
pub fn schema_version(conn: &Connection) -> Result<i64, rusqlite::Error> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
             version    INTEGER PRIMARY KEY,
             applied_at TEXT NOT NULL
         );",
    )?;
    conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )
}

/// Apply every migration the database is missing.
///
/// # Errors
/// [`StateError::SchemaTooNew`] when the store is from a newer Nexa, or
/// [`StateError::Migration`] when a statement fails (the transaction is rolled back).
pub fn apply_migrations(conn: &mut Connection, path: &std::path::Path) -> Result<i64, StateError> {
    let current = schema_version(conn).map_err(|e| StateError::db(path, e))?;
    if current > LATEST_SCHEMA {
        return Err(StateError::SchemaTooNew {
            found: current,
            supported: LATEST_SCHEMA,
        });
    }
    for (index, (name, sql)) in MIGRATIONS.iter().enumerate() {
        let version = index as i64 + 1;
        if version <= current {
            continue;
        }
        let tx = conn.transaction().map_err(|e| StateError::db(path, e))?;
        tx.execute_batch(sql).map_err(|e| StateError::Migration {
            version,
            detail: format!("{name}: {e}"),
        })?;
        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
            rusqlite::params![version, chrono::Utc::now().to_rfc3339()],
        )
        .map_err(|e| StateError::Migration {
            version,
            detail: e.to_string(),
        })?;
        tx.commit().map_err(|e| StateError::db(path, e))?;
        tracing::debug!(version, name, "applied migration");
    }
    Ok(LATEST_SCHEMA)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn applies_all_migrations_once() {
        let mut conn = Connection::open_in_memory().unwrap();
        let path = std::path::Path::new("<memory>");
        assert_eq!(apply_migrations(&mut conn, path).unwrap(), LATEST_SCHEMA);
        assert_eq!(schema_version(&conn).unwrap(), LATEST_SCHEMA);
        // Idempotent.
        assert_eq!(apply_migrations(&mut conn, path).unwrap(), LATEST_SCHEMA);
    }

    #[test]
    fn migrates_existing_item_statuses() {
        // A database written by the first schema version must upgrade without losing items.
        let mut conn = Connection::open_in_memory().unwrap();
        let path = std::path::Path::new("<memory>");
        let initial = MIGRATIONS.first().expect("initial migration").1;
        conn.execute_batch(initial).unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_migrations (
                 version    INTEGER PRIMARY KEY,
                 applied_at TEXT NOT NULL
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (1, 'x')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO operations (kind, scope, status, started_at, plan_json)
             VALUES ('install', 'user', 'succeeded', '2026-01-01T00:00:00Z', '{}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO operation_items
                (operation_id, position, package_id, action, status)
             VALUES (1, 0, 'firefox', 'install', 'applied')",
            [],
        )
        .unwrap();

        assert_eq!(apply_migrations(&mut conn, path).unwrap(), LATEST_SCHEMA);
        let status: String = conn
            .query_row(
                "SELECT status FROM operation_items WHERE package_id='firefox'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, "installed");
        // The new vocabulary is accepted and unknown values still are not.
        conn.execute(
            "UPDATE operation_items SET status='kept' WHERE package_id='firefox'",
            [],
        )
        .unwrap();
        assert!(
            conn.execute(
                "UPDATE operation_items SET status='applied' WHERE package_id='firefox'",
                []
            )
            .is_err()
        );
    }

    #[test]
    fn refuses_a_newer_schema() {
        let mut conn = Connection::open_in_memory().unwrap();
        let path = std::path::Path::new("<memory>");
        apply_migrations(&mut conn, path).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (99, 'x')",
            [],
        )
        .unwrap();
        assert!(matches!(
            apply_migrations(&mut conn, path),
            Err(StateError::SchemaTooNew { found: 99, .. })
        ));
    }

    #[test]
    fn creates_the_expected_tables() {
        let mut conn = Connection::open_in_memory().unwrap();
        apply_migrations(&mut conn, std::path::Path::new("<memory>")).unwrap();
        for table in [
            "repositories",
            "package_cache",
            "operations",
            "operation_items",
            "profiles",
            "generations",
            "trusted_metadata",
            "diagnostics",
        ] {
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 1, "missing table {table}");
        }
    }
}
