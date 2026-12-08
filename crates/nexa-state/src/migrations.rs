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
    (
        "0005_ownership",
        include_str!("../migrations/0005_ownership.sql"),
    ),
    (
        "0006_ambiguous_outcome",
        include_str!("../migrations/0006_ambiguous_outcome.sql"),
    ),
    (
        "0007_item_identifier",
        include_str!("../migrations/0007_item_identifier.sql"),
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
    // `PRAGMA foreign_keys` is a no-op inside a transaction, and migrations 0002 and 0004
    // rebuild tables that other tables reference (`operation_items`, `operations`). Enforcement
    // is therefore switched off for the whole upgrade and switched back on afterwards, once the
    // rebuilt tables are complete; every copied id is preserved, so no reference dangles.
    conn.pragma_update(None, "foreign_keys", "OFF")
        .map_err(|e| StateError::db(path, e))?;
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
    conn.pragma_update(None, "foreign_keys", "ON")
        .map_err(|e| StateError::db(path, e))?;
    // `PRAGMA foreign_key_check` reports violations as rows; a clean schema returns none. A
    // rebuild with a typo in the copied columns would otherwise only fail much later, when some
    // unrelated write tripped over the orphaned rows.
    let mut check = conn
        .prepare("PRAGMA foreign_key_check")
        .map_err(|e| StateError::db(path, e))?;
    let mut rows = check.query([]).map_err(|e| StateError::db(path, e))?;
    if let Some(row) = rows.next().map_err(|e| StateError::db(path, e))? {
        let table: String = row.get(0).unwrap_or_else(|_| "<unknown>".to_string());
        return Err(StateError::Migration {
            version: LATEST_SCHEMA,
            detail: format!("migrations left a foreign key violation in table {table}"),
        });
    }
    drop(rows);
    drop(check);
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
    fn the_ownership_columns_appear_and_old_items_are_attributed_to_nix() {
        // Migration 5 adds `backend` and `source` to items. An item written before it existed was
        // written by a Nexa that only knew Nix, so the migration says so rather than leaving a
        // NULL that would make every old install look like somebody else's.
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

        apply_migrations(&mut conn, path).unwrap();
        let (backend, source): (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT backend, source FROM operation_items WHERE package_id='firefox'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(backend.as_deref(), Some("nix"));
        assert_eq!(source.as_deref(), Some("nexa"));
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
    fn publish_is_an_accepted_operation_kind() {
        let mut conn = Connection::open_in_memory().unwrap();
        apply_migrations(&mut conn, std::path::Path::new("<memory>")).unwrap();
        conn.execute(
            "INSERT INTO operations (kind, scope, status, started_at, plan_json)
             VALUES ('publish', 'user', 'succeeded', '2026-01-01T00:00:00Z', '{}')",
            [],
        )
        .unwrap();
        // The widened CHECK constraint is still a constraint.
        assert!(
            conn.execute(
                "INSERT INTO operations (kind, scope, status, started_at, plan_json)
                 VALUES ('bogus', 'user', 'succeeded', '2026-01-01T00:00:00Z', '{}')",
                []
            )
            .is_err()
        );
    }

    #[test]
    fn foreign_keys_are_enforced_after_the_rebuild() {
        // 0004 rebuilds `operations`; the pragma has to be back on afterwards, or a dangling
        // `operation_items.operation_id` would be accepted.
        let mut conn = Connection::open_in_memory().unwrap();
        apply_migrations(&mut conn, std::path::Path::new("<memory>")).unwrap();
        let enabled: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .unwrap();
        assert_eq!(enabled, 1);
        assert!(
            conn.execute(
                "INSERT INTO operation_items
                    (operation_id, position, package_id, action, status)
                 VALUES (4242, 0, 'firefox', 'install', 'planned')",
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
