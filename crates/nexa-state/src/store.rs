//! The state store.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension as _, Row, params};

use crate::error::StateError;
use crate::history::{
    HistoryEntry, OperationItem, OperationKind, OperationStatus, RepositoryRecord, RepositoryTrust,
    Scope, StoredOperation,
};
use crate::migrations;
use crate::ownership::{InstallRecord, RemovalRecord};

/// A SQLite-backed store.
///
/// All methods take `&self`. The connection lives behind a [`Mutex`] because `rusqlite::Connection`
/// is `Send` but not `Sync`, while callers (the transaction engine, profile manager, GUI) hold a
/// `&StateStore` across `await` points. The lock is only ever held for the duration of one
/// statement, so it serialises writes without serialising whole operations.
#[derive(Debug)]
pub struct StateStore {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl StateStore {
    /// Open (creating if needed) a store at `path`, applying migrations.
    ///
    /// # Errors
    /// [`StateError::Database`] on I/O or SQL problems, [`StateError::Migration`] when a
    /// migration fails, [`StateError::SchemaTooNew`] for a newer store.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StateError> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| StateError::Database {
                path: path.clone(),
                source: rusqlite::Error::InvalidPath(e.to_string().into()),
            })?;
        }
        let mut conn = Connection::open(&path).map_err(|e| StateError::db(&path, e))?;
        Self::configure(&conn, &path)?;
        migrations::apply_migrations(&mut conn, &path)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path,
        })
    }

    /// An in-memory store, for tests and `--state :memory:`.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn open_in_memory() -> Result<Self, StateError> {
        let path = PathBuf::from(":memory:");
        let mut conn = Connection::open_in_memory().map_err(|e| StateError::db(&path, e))?;
        Self::configure(&conn, &path)?;
        migrations::apply_migrations(&mut conn, &path)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path,
        })
    }

    fn configure(conn: &Connection, path: &Path) -> Result<(), StateError> {
        // WAL keeps readers (a GUI, a second CLI) from blocking writers; `busy_timeout`
        // makes short overlapping CLI invocations wait instead of failing.
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(|e| StateError::db(path, e))?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(|e| StateError::db(path, e))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| StateError::db(path, e))?;
        Ok(())
    }

    /// Path of the database file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Borrow the connection for one statement.
    fn conn(&self) -> Result<MutexGuard<'_, Connection>, StateError> {
        self.conn.lock().map_err(|_| StateError::Corrupt {
            detail: "state store lock poisoned by a panicking writer".to_string(),
        })
    }

    /// Run `PRAGMA integrity_check`.
    ///
    /// # Errors
    /// [`StateError::Corrupt`] when SQLite reports damage, [`StateError::Database`] when
    /// the pragma itself cannot run.
    pub fn integrity_check(&self) -> Result<(), StateError> {
        let report: String = self
            .conn()?
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .map_err(|e| StateError::db(&self.path, e))?;
        if report == "ok" {
            Ok(())
        } else {
            Err(StateError::Corrupt { detail: report })
        }
    }

    /// Current schema version.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn schema_version(&self) -> Result<i64, StateError> {
        let conn = self.conn()?;
        migrations::schema_version(&conn).map_err(|e| StateError::db(&self.path, e))
    }

    // ---- operations -------------------------------------------------------

    /// Record the start of an operation and return its id.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn begin_operation(
        &self,
        kind: OperationKind,
        scope: Scope,
        plan_json: &str,
        dry_run: bool,
    ) -> Result<i64, StateError> {
        self.conn()?
            .execute(
                "INSERT INTO operations (kind, scope, status, started_at, plan_json, dry_run)
                 VALUES (?1, ?2, 'running', ?3, ?4, ?5)",
                params![
                    kind.as_str(),
                    scope.as_str(),
                    Utc::now().to_rfc3339(),
                    plan_json,
                    i64::from(dry_run)
                ],
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        Ok(self.conn()?.last_insert_rowid())
    }

    /// Attach the target profile and starting generation to an operation.
    ///
    /// # Errors
    /// [`StateError::NotFound`] if the operation does not exist.
    pub fn set_operation_profile(
        &self,
        operation: i64,
        profile: &str,
        generation_before: Option<u64>,
    ) -> Result<(), StateError> {
        let changed = self
            .conn()?
            .execute(
                "UPDATE operations SET profile = ?2, generation_before = ?3
                 WHERE id = ?1 AND status = 'running'",
                params![operation, profile, generation_before.map(|g| g as i64)],
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        if changed == 0 {
            return Err(StateError::NotFound {
                entity: "running operation",
                id: operation.to_string(),
            });
        }
        Ok(())
    }

    /// Record plan items.
    ///
    /// # Errors
    /// [`StateError::NotFound`] if the operation does not exist.
    pub fn record_items(&self, operation: i64, items: &[OperationItem]) -> Result<(), StateError> {
        let conn = self.conn()?;
        let tx = conn
            .unchecked_transaction()
            .map_err(|e| StateError::db(&self.path, e))?;
        for (position, item) in items.iter().enumerate() {
            tx.execute(
                "INSERT INTO operation_items
                   (operation_id, position, package_id, version, store_path, action, status,
                    detail, backend, source, identifier)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    operation,
                    position as i64,
                    item.package_id,
                    item.version,
                    item.store_path,
                    item.action,
                    item.status,
                    item.detail,
                    item.backend,
                    item.source,
                    item.identifier
                ],
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        }
        tx.commit().map_err(|e| StateError::db(&self.path, e))?;
        Ok(())
    }

    /// Update one item's status.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn update_item_status(
        &self,
        operation: i64,
        package_id: &str,
        status: &str,
        detail: Option<&str>,
    ) -> Result<(), StateError> {
        self.conn()?
            .execute(
                "UPDATE operation_items SET status = ?3, detail = COALESCE(?4, detail)
                 WHERE operation_id = ?1 AND package_id = ?2",
                params![operation, package_id, status, detail],
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        Ok(())
    }

    /// Finish an operation.
    ///
    /// # Errors
    /// [`StateError::NotFound`] if the operation does not exist.
    pub fn finish_operation(
        &self,
        operation: i64,
        status: OperationStatus,
        error: Option<&str>,
    ) -> Result<(), StateError> {
        self.finish_operation_with_generation(operation, status, error, None)
    }

    /// Finish an operation, recording the resulting generation.
    ///
    /// # Errors
    /// [`StateError::NotFound`] if the operation does not exist.
    pub fn finish_operation_with_generation(
        &self,
        operation: i64,
        status: OperationStatus,
        error: Option<&str>,
        generation_after: Option<u64>,
    ) -> Result<(), StateError> {
        let changed = self
            .conn()?
            .execute(
                "UPDATE operations
                    SET status = ?2,
                        finished_at = ?3,
                        error = ?4,
                        generation_after = COALESCE(?5, generation_after)
                  WHERE id = ?1",
                params![
                    operation,
                    status.as_str(),
                    Utc::now().to_rfc3339(),
                    error,
                    generation_after.map(|g| g as i64)
                ],
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        if changed == 0 {
            return Err(StateError::NotFound {
                entity: "operation",
                id: operation.to_string(),
            });
        }
        Ok(())
    }

    /// Recent history, newest first.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn history(&self, limit: u32) -> Result<Vec<HistoryEntry>, StateError> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, scope, status, started_at, finished_at, profile,
                        generation_before, generation_after, dry_run
                   FROM operations
                  ORDER BY id DESC
                  LIMIT ?1",
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        let rows = stmt
            .query_map([limit], history_row)
            .map_err(|e| StateError::db(&self.path, e))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| StateError::db(&self.path, e))?);
        }
        Ok(out)
    }

    /// One operation with its items.
    ///
    /// # Errors
    /// [`StateError::NotFound`] if the operation does not exist.
    pub fn operation(&self, id: i64) -> Result<StoredOperation, StateError> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, scope, status, started_at, finished_at, profile,
                        generation_before, generation_after, dry_run, plan_json, error
                   FROM operations WHERE id = ?1",
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        let (entry, plan_json, error) = stmt
            .query_row([id], |row| {
                let entry = history_row(row)?;
                let plan: String = row.get(10)?;
                let error: Option<String> = row.get(11)?;
                Ok((entry, plan, error))
            })
            .optional()
            .map_err(|e| StateError::db(&self.path, e))?
            .ok_or_else(|| StateError::NotFound {
                entity: "operation",
                id: id.to_string(),
            })?;

        let mut item_stmt = conn
            .prepare(
                "SELECT package_id, version, store_path, action, status, detail, backend, source,
                        identifier
                   FROM operation_items WHERE operation_id = ?1 ORDER BY position",
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        let items: Vec<OperationItem> = item_stmt
            .query_map([id], |row| {
                Ok(OperationItem {
                    package_id: row.get(0)?,
                    version: row.get(1)?,
                    store_path: row.get(2)?,
                    action: row.get(3)?,
                    status: row.get(4)?,
                    detail: row.get(5)?,
                    backend: row.get(6)?,
                    source: row.get(7)?,
                    identifier: row.get(8)?,
                })
            })
            .map_err(|e| StateError::db(&self.path, e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| StateError::db(&self.path, e))?;

        Ok(StoredOperation {
            entry,
            plan_json,
            error,
            items,
        })
    }

    /// Find operations that were left `running` by an interrupted process.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn unfinished_operations(&self) -> Result<Vec<i64>, StateError> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare("SELECT id FROM operations WHERE status = 'running' ORDER BY id")
            .map_err(|e| StateError::db(&self.path, e))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, i64>(0))
            .map_err(|e| StateError::db(&self.path, e))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| StateError::db(&self.path, e))?);
        }
        Ok(out)
    }

    /// Mark an interrupted operation as recovered with an explanation.
    ///
    /// # Errors
    /// [`StateError::NotFound`] if the operation does not exist.
    pub fn mark_recovered(&self, id: i64, note: &str) -> Result<(), StateError> {
        self.finish_operation(id, OperationStatus::Recovered, Some(note))
    }

    /// Every package a *succeeded* install operation put on the machine through `backend`.
    ///
    /// This is the ledger half of the ownership question. It is deliberately not a cache of what
    /// is installed: it says what Nexa *did*, and the backend is asked separately what *is*.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn install_records(&self) -> Result<Vec<InstallRecord>, StateError> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT i.backend, i.package_id, o.id, o.finished_at,
                        COALESCE(i.identifier, i.package_id)
                   FROM operation_items i
                   JOIN operations o ON o.id = i.operation_id
                  WHERE o.kind = 'install'
                    AND o.status = 'succeeded'
                    AND o.dry_run = 0
                    AND i.action = 'install'
                    AND i.status = 'installed'
                    AND i.backend IS NOT NULL
                  ORDER BY o.id",
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(InstallRecord {
                    backend: row.get(0)?,
                    // The identifier, not the package id: this is what a manager's listing can be
                    // compared against, and it is what `remove` asks the backend for. The package
                    // id the user typed is not needed to answer "is it still there".
                    package: row.get(4)?,
                    operation: row.get(2)?,
                    finished_at: row.get(3)?,
                })
            })
            .map_err(|e| StateError::db(&self.path, e))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| StateError::db(&self.path, e))?);
        }
        Ok(out)
    }

    /// Successful removals: `(backend, identifier, operation)` for every item a *succeeded*,
    /// non-dry-run `remove` operation took away.
    ///
    /// The complement of [`Self::install_records`], and needed for the same reason: a list built
    /// from installs alone would keep showing a package after a confirmed removal. Rows come back
    /// oldest first, so a caller can take the newest per pair.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn removed_items(&self) -> Result<Vec<(String, String, i64)>, StateError> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT i.backend, COALESCE(i.identifier, i.package_id), o.id
                   FROM operation_items i
                   JOIN operations o ON o.id = i.operation_id
                  WHERE o.kind = 'remove'
                    AND o.status = 'succeeded'
                    AND o.dry_run = 0
                    AND i.action = 'remove'
                    AND i.status = 'removed'
                    AND i.backend IS NOT NULL
                  ORDER BY o.id",
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .map_err(|e| StateError::db(&self.path, e))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| StateError::db(&self.path, e))?);
        }
        Ok(out)
    }

    /// The install records for one backend and one identifier in that backend's vocabulary.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn install_records_for(
        &self,
        backend: &str,
        identifier: &str,
    ) -> Result<Vec<InstallRecord>, StateError> {
        // Matched on the identifier, which is what a listing and a `remove` both speak. The
        // caller passes the plan's identifier for exactly that reason.
        Ok(self
            .install_records()?
            .into_iter()
            .filter(|record| record.backend == backend && record.package == identifier)
            .collect())
    }

    /// Every confirmed removal, in the backend's own vocabulary.
    ///
    /// The other half of the ownership question and of `verify`: an install a later removal has
    /// superseded is history, not something to ask the manager about.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn removals(&self) -> Result<Vec<RemovalRecord>, StateError> {
        Ok(self
            .removed_items()?
            .into_iter()
            .map(|(backend, package, operation)| RemovalRecord {
                backend,
                package,
                operation,
            })
            .collect())
    }

    // ---- repositories -----------------------------------------------------

    /// Insert or replace a repository record.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn upsert_repository(&self, record: &RepositoryRecord) -> Result<(), StateError> {
        let channels = serde_json::to_string(&record.channels).map_err(|e| StateError::Decode {
            field: "channels",
            detail: e.to_string(),
        })?;
        let keys =
            serde_json::to_string(&record.trusted_keyids).map_err(|e| StateError::Decode {
                field: "trusted_keyids",
                detail: e.to_string(),
            })?;
        let fingerprints =
            serde_json::to_string(&record.root_fingerprints).map_err(|e| StateError::Decode {
                field: "root_fingerprints",
                detail: e.to_string(),
            })?;
        self.conn()?
            .execute(
                "INSERT INTO repositories
                   (id, url, kind, channels, trusted_keyids, enabled, added_at, last_synced_at,
                    root_fingerprints, trust_on_first_use)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(id) DO UPDATE SET
                   url = excluded.url,
                   kind = excluded.kind,
                   channels = excluded.channels,
                   trusted_keyids = excluded.trusted_keyids,
                   enabled = excluded.enabled,
                   last_synced_at = excluded.last_synced_at,
                   root_fingerprints = excluded.root_fingerprints,
                   trust_on_first_use = excluded.trust_on_first_use",
                params![
                    record.id,
                    record.url,
                    record.kind,
                    channels,
                    keys,
                    i64::from(record.enabled),
                    record.added_at.to_rfc3339(),
                    record.last_synced_at.map(|t| t.to_rfc3339()),
                    fingerprints,
                    i64::from(record.trust_on_first_use)
                ],
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        Ok(())
    }

    /// All repositories, ordered by id.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn repositories(&self) -> Result<Vec<RepositoryRecord>, StateError> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, url, kind, channels, trusted_keyids, enabled, added_at, last_synced_at,
                        root_fingerprints, trust_on_first_use
                   FROM repositories ORDER BY id",
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        let rows = stmt
            .query_map([], repository_row)
            .map_err(|e| StateError::db(&self.path, e))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| StateError::db(&self.path, e))?);
        }
        Ok(out)
    }

    /// Remove a repository.
    ///
    /// # Errors
    /// [`StateError::NotFound`] if it is not registered.
    pub fn remove_repository(&self, id: &str) -> Result<(), StateError> {
        let changed = self
            .conn()?
            .execute("DELETE FROM repositories WHERE id = ?1", [id])
            .map_err(|e| StateError::db(&self.path, e))?;
        if changed == 0 {
            return Err(StateError::NotFound {
                entity: "repository",
                id: id.to_string(),
            });
        }
        Ok(())
    }

    /// The trust state recorded for a repository.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn repository_trust(&self, id: &str) -> Result<Option<RepositoryTrust>, StateError> {
        self.conn()?
            .query_row(
                "SELECT trusted_root, versions, metadata_fetched_at, root_fingerprints,
                        trust_on_first_use
                   FROM repositories WHERE id = ?1",
                [id],
                |row| {
                    let fetched: Option<String> = row.get(2)?;
                    let fingerprints: String = row.get(3)?;
                    Ok(RepositoryTrust {
                        trusted_root: row.get(0)?,
                        versions: row.get(1)?,
                        metadata_fetched_at: fetched.as_deref().and_then(|t| parse_time(t).ok()),
                        root_fingerprints: serde_json::from_str(&fingerprints).unwrap_or_default(),
                        trust_on_first_use: row.get::<_, i64>(4)? != 0,
                    })
                },
            )
            .optional()
            .map_err(|e| StateError::db(&self.path, e))
    }

    /// Record the trust state that a successful sync established.
    ///
    /// Written in one statement so a crash cannot leave a new root beside stale versions,
    /// which would be read as a rollback on the next run.
    ///
    /// # Errors
    /// [`StateError::NotFound`] when the repository is not registered, plus SQL failures.
    pub fn set_repository_trust(
        &self,
        id: &str,
        trust: &RepositoryTrust,
        synced_at: DateTime<Utc>,
    ) -> Result<(), StateError> {
        let fingerprints =
            serde_json::to_string(&trust.root_fingerprints).map_err(|e| StateError::Decode {
                field: "root_fingerprints",
                detail: e.to_string(),
            })?;
        let changed = self
            .conn()?
            .execute(
                "UPDATE repositories
                    SET trusted_root = ?2,
                        versions = ?3,
                        metadata_fetched_at = ?4,
                        root_fingerprints = ?5,
                        trust_on_first_use = ?6,
                        last_synced_at = ?7
                  WHERE id = ?1",
                params![
                    id,
                    trust.trusted_root,
                    trust.versions,
                    trust.metadata_fetched_at.map(|t| t.to_rfc3339()),
                    fingerprints,
                    i64::from(trust.trust_on_first_use),
                    synced_at.to_rfc3339(),
                ],
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        if changed == 0 {
            return Err(StateError::NotFound {
                entity: "repository",
                id: id.to_string(),
            });
        }
        Ok(())
    }

    /// Set only the first-use flag, before a sync attempts to establish trust.
    ///
    /// # Errors
    /// [`StateError::NotFound`] when the repository is not registered, plus SQL failures.
    pub fn set_trust_on_first_use(&self, id: &str, allowed: bool) -> Result<(), StateError> {
        let changed = self
            .conn()?
            .execute(
                "UPDATE repositories SET trust_on_first_use = ?2 WHERE id = ?1",
                params![id, i64::from(allowed)],
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        if changed == 0 {
            return Err(StateError::NotFound {
                entity: "repository",
                id: id.to_string(),
            });
        }
        Ok(())
    }

    /// Mark a repository as synced now.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn touch_repository(&self, id: &str) -> Result<(), StateError> {
        self.conn()?
            .execute(
                "UPDATE repositories SET last_synced_at = ?2 WHERE id = ?1",
                params![id, Utc::now().to_rfc3339()],
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        Ok(())
    }

    // ---- trusted metadata -------------------------------------------------

    /// Persist verified TUF metadata bytes for replay/rollback protection.
    ///
    /// # Errors
    /// Propagates SQL failures (including an unknown repository id).
    pub fn store_trusted_metadata(
        &self,
        repository: &str,
        role: &str,
        version: u64,
        bytes: &[u8],
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<(), StateError> {
        self.conn()?
            .execute(
                "INSERT INTO trusted_metadata (repository, role, version, bytes, fetched_at, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(repository, role) DO UPDATE SET
                   version = excluded.version,
                   bytes = excluded.bytes,
                   fetched_at = excluded.fetched_at,
                   expires_at = excluded.expires_at",
                params![
                    repository,
                    role,
                    version as i64,
                    bytes,
                    Utc::now().to_rfc3339(),
                    expires_at.map(|t| t.to_rfc3339())
                ],
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        Ok(())
    }

    /// Load persisted metadata for a role.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn trusted_metadata(
        &self,
        repository: &str,
        role: &str,
    ) -> Result<Option<(u64, Vec<u8>)>, StateError> {
        self.conn()?
            .query_row(
                "SELECT version, bytes FROM trusted_metadata WHERE repository = ?1 AND role = ?2",
                params![repository, role],
                |row| Ok((row.get::<_, i64>(0)? as u64, row.get::<_, Vec<u8>>(1)?)),
            )
            .optional()
            .map_err(|e| StateError::db(&self.path, e))
    }

    // ---- diagnostics ------------------------------------------------------

    /// Record a diagnostic event.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn record_diagnostic(
        &self,
        level: &str,
        code: &str,
        message: &str,
        context: Option<&str>,
    ) -> Result<(), StateError> {
        self.conn()?
            .execute(
                "INSERT INTO diagnostics (recorded_at, level, code, message, context)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![Utc::now().to_rfc3339(), level, code, message, context],
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        Ok(())
    }

    /// Count diagnostics recorded since a timestamp.
    ///
    /// # Errors
    /// Propagates SQL failures.
    pub fn diagnostic_count_since(&self, since: DateTime<Utc>) -> Result<u64, StateError> {
        let count: i64 = self
            .conn()?
            .query_row(
                "SELECT COUNT(*) FROM diagnostics WHERE recorded_at >= ?1",
                [since.to_rfc3339()],
                |row| row.get(0),
            )
            .map_err(|e| StateError::db(&self.path, e))?;
        Ok(u64::try_from(count).unwrap_or(0))
    }
}

fn history_row(row: &Row<'_>) -> rusqlite::Result<HistoryEntry> {
    let kind: String = row.get(1)?;
    let scope: String = row.get(2)?;
    let status: String = row.get(3)?;
    let started: String = row.get(4)?;
    let finished: Option<String> = row.get(5)?;
    Ok(HistoryEntry {
        id: row.get(0)?,
        kind: OperationKind::parse(&kind).unwrap_or(OperationKind::Verify),
        scope: Scope::parse(&scope).unwrap_or(Scope::User),
        status: OperationStatus::parse(&status).unwrap_or(OperationStatus::Failed),
        started_at: parse_time(&started)?,
        finished_at: finished.as_deref().and_then(|t| parse_time(t).ok()),
        profile: row.get(6)?,
        generation_before: row.get::<_, Option<i64>>(7)?.map(|g| g as u64),
        generation_after: row.get::<_, Option<i64>>(8)?.map(|g| g as u64),
        dry_run: row.get::<_, i64>(9)? != 0,
    })
}

fn repository_row(row: &Row<'_>) -> rusqlite::Result<RepositoryRecord> {
    let channels: String = row.get(3)?;
    let keys: String = row.get(4)?;
    let added: String = row.get(6)?;
    let synced: Option<String> = row.get(7)?;
    let fingerprints: String = row.get(8)?;
    Ok(RepositoryRecord {
        id: row.get(0)?,
        url: row.get(1)?,
        kind: row.get(2)?,
        channels: serde_json::from_str(&channels).unwrap_or_default(),
        trusted_keyids: serde_json::from_str(&keys).unwrap_or_default(),
        enabled: row.get::<_, i64>(5)? != 0,
        added_at: parse_time(&added)?,
        last_synced_at: synced.as_deref().and_then(|t| parse_time(t).ok()),
        root_fingerprints: serde_json::from_str(&fingerprints).unwrap_or_default(),
        trust_on_first_use: row.get::<_, i64>(9)? != 0,
    })
}

fn parse_time(raw: &str) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
        })
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::*;

    fn store() -> StateStore {
        StateStore::open_in_memory().unwrap()
    }

    #[test]
    fn records_a_complete_operation() {
        let store = store();
        let id = store
            .begin_operation(OperationKind::Install, Scope::User, "{}", false)
            .unwrap();
        store
            .set_operation_profile(id, "/home/u/.local/state/nexa/profile", Some(3))
            .unwrap();
        store
            .record_items(
                id,
                &[OperationItem {
                    package_id: "firefox".into(),
                    version: Some("128.0.0".into()),
                    store_path: Some("/nix/store/x-firefox".into()),
                    action: "install".into(),
                    status: "pending".into(),
                    detail: None,
                    backend: Some("nix".into()),
                    source: Some("nexa".into()),
                    identifier: None,
                }],
            )
            .unwrap();
        store
            .update_item_status(id, "firefox", "installed", None)
            .unwrap();
        store
            .finish_operation_with_generation(id, OperationStatus::Succeeded, None, Some(4))
            .unwrap();

        let operation = store.operation(id).unwrap();
        assert_eq!(operation.entry.status, OperationStatus::Succeeded);
        assert_eq!(operation.entry.generation_before, Some(3));
        assert_eq!(operation.entry.generation_after, Some(4));
        assert_eq!(operation.items.len(), 1);
        assert_eq!(operation.items[0].status, "installed");
        assert_eq!(operation.items[0].backend.as_deref(), Some("nix"));
        assert_eq!(operation.items[0].source.as_deref(), Some("nexa"));
        assert!(operation.entry.duration().is_some());
    }

    #[test]
    fn history_is_newest_first_and_limited() {
        let store = store();
        for _ in 0..3 {
            let id = store
                .begin_operation(OperationKind::Sync, Scope::User, "{}", false)
                .unwrap();
            store
                .finish_operation(id, OperationStatus::Succeeded, None)
                .unwrap();
        }
        let history = store.history(2).unwrap();
        assert_eq!(history.len(), 2);
        assert!(history[0].id > history[1].id);
    }

    #[test]
    fn failed_operations_keep_the_error() {
        let store = store();
        let id = store
            .begin_operation(OperationKind::Install, Scope::User, "{}", false)
            .unwrap();
        store
            .finish_operation(id, OperationStatus::Failed, Some("build failed: boom"))
            .unwrap();
        let operation = store.operation(id).unwrap();
        assert_eq!(operation.entry.status, OperationStatus::Failed);
        assert_eq!(operation.error.as_deref(), Some("build failed: boom"));
    }

    #[test]
    fn an_ambiguous_outcome_survives_the_round_trip() {
        // The migration admits the value and the parser knows it; the point of the test is that a
        // reader gets `Ambiguous` back, not the `Failed` that `parse` falls back to.
        let store = store();
        let id = store
            .begin_operation(OperationKind::Install, Scope::System, "{}", false)
            .unwrap();
        store
            .record_items(
                id,
                &[OperationItem {
                    package_id: "hello".into(),
                    version: None,
                    store_path: None,
                    action: "install".into(),
                    status: "ambiguous".into(),
                    detail: Some("apt said it failed; dpkg-query says it is there".into()),
                    backend: Some("apt".into()),
                    source: Some("native".into()),
                    identifier: None,
                }],
            )
            .unwrap();
        store
            .finish_operation(
                id,
                OperationStatus::Ambiguous,
                Some("manager and system disagree"),
            )
            .unwrap();

        let operation = store.operation(id).unwrap();
        assert_eq!(operation.entry.status, OperationStatus::Ambiguous);
        assert_eq!(operation.items[0].status, "ambiguous");
        assert_eq!(operation.items[0].backend.as_deref(), Some("apt"));
        assert!(store.install_records().unwrap().is_empty());
    }

    #[test]
    fn a_confirmed_removal_is_read_back_as_a_removal() {
        // A list built from installs minus removals needs the removal side, and it must exclude
        // failed and dry-run attempts, which changed nothing.
        let store = store();
        let install = store
            .begin_operation(OperationKind::Install, Scope::User, "{}", false)
            .unwrap();
        store
            .record_items(
                install,
                &[OperationItem {
                    package_id: "calculator".into(),
                    version: None,
                    store_path: None,
                    action: "install".into(),
                    status: "installed".into(),
                    detail: None,
                    backend: Some("flatpak".into()),
                    source: Some("flatpak".into()),
                    identifier: None,
                }],
            )
            .unwrap();
        store
            .finish_operation(install, OperationStatus::Succeeded, None)
            .unwrap();

        let remove = store
            .begin_operation(OperationKind::Remove, Scope::User, "{}", false)
            .unwrap();
        store
            .record_items(
                remove,
                &[OperationItem {
                    package_id: "calculator".into(),
                    version: None,
                    store_path: None,
                    action: "remove".into(),
                    status: "removed".into(),
                    detail: None,
                    backend: Some("flatpak".into()),
                    source: Some("flatpak".into()),
                    identifier: None,
                }],
            )
            .unwrap();
        store
            .finish_operation(remove, OperationStatus::Succeeded, None)
            .unwrap();

        assert_eq!(
            store.removed_items().unwrap(),
            vec![("flatpak".to_string(), "calculator".to_string(), remove)]
        );
        assert_eq!(store.install_records().unwrap().len(), 1);
    }

    #[test]
    fn the_ledger_remembers_the_name_the_manager_uses() {
        // The live apt job found this: `nexa install nexa-live-test` recorded the item under the
        // id the user typed, apt calls the package `hello`, and every later comparison against
        // apt's listing therefore saw a successfully installed package as missing.
        let store = store();
        let id = store
            .begin_operation(OperationKind::Install, Scope::User, "{}", false)
            .unwrap();
        store
            .record_items(
                id,
                &[OperationItem {
                    package_id: "nexa-live-test".into(),
                    version: None,
                    store_path: None,
                    action: "install".into(),
                    status: "installed".into(),
                    detail: None,
                    backend: Some("apt".into()),
                    source: Some("native".into()),
                    identifier: Some("hello".into()),
                }],
            )
            .unwrap();
        store
            .finish_operation(id, OperationStatus::Succeeded, None)
            .unwrap();

        // The record answers "is it still there" in the manager's vocabulary...
        let records = store.install_records().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].package, "hello");
        assert!(store.install_records_for("apt", "hello").unwrap().len() == 1);
        assert!(
            store
                .install_records_for("apt", "nexa-live-test")
                .unwrap()
                .is_empty()
        );
        // ...and keeps the id the user typed with the item, so history still reads as they
        // typed it.
        assert_eq!(
            store.operation(id).unwrap().items[0].package_id,
            "nexa-live-test"
        );
    }

    #[test]
    fn an_item_with_no_identifier_falls_back_to_its_package_id() {
        // Every row written before migration 7 has no identifier, and for every backend that uses
        // one name for both the fallback is the right answer.
        let store = store();
        let id = store
            .begin_operation(OperationKind::Install, Scope::User, "{}", false)
            .unwrap();
        store
            .record_items(
                id,
                &[OperationItem {
                    package_id: "firefox".into(),
                    version: None,
                    store_path: None,
                    action: "install".into(),
                    status: "installed".into(),
                    detail: None,
                    backend: Some("nix".into()),
                    source: Some("nexa".into()),
                    identifier: None,
                }],
            )
            .unwrap();
        store
            .finish_operation(id, OperationStatus::Succeeded, None)
            .unwrap();
        assert_eq!(store.install_records().unwrap()[0].package, "firefox");
    }

    #[test]
    fn a_dry_run_removal_is_not_a_removal() {
        let store = store();
        let id = store
            .begin_operation(OperationKind::Remove, Scope::User, "{}", true)
            .unwrap();
        store
            .record_items(
                id,
                &[OperationItem {
                    package_id: "calculator".into(),
                    version: None,
                    store_path: None,
                    action: "remove".into(),
                    status: "removed".into(),
                    detail: None,
                    backend: Some("flatpak".into()),
                    source: Some("flatpak".into()),
                    identifier: None,
                }],
            )
            .unwrap();
        store
            .finish_operation(id, OperationStatus::Succeeded, None)
            .unwrap();
        assert!(store.removed_items().unwrap().is_empty());
    }

    #[test]
    fn unfinished_operations_are_discoverable() {
        let store = store();
        let id = store
            .begin_operation(OperationKind::Install, Scope::User, "{}", false)
            .unwrap();
        assert_eq!(store.unfinished_operations().unwrap(), vec![id]);
        store.mark_recovered(id, "profile unchanged").unwrap();
        assert!(store.unfinished_operations().unwrap().is_empty());
        assert_eq!(
            store.operation(id).unwrap().entry.status,
            OperationStatus::Recovered
        );
    }

    #[test]
    fn repository_lifecycle() {
        let store = store();
        let record = RepositoryRecord {
            id: "official".into(),
            url: "https://packages.nexa.example/".into(),
            kind: "official".into(),
            channels: vec!["stable".into(), "testing".into()],
            trusted_keyids: vec!["root".into()],
            enabled: true,
            added_at: Utc::now(),
            last_synced_at: None,
            root_fingerprints: vec!["a".repeat(64)],
            trust_on_first_use: true,
        };
        store.upsert_repository(&record).unwrap();
        let loaded = store.repositories().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].channels, vec!["stable", "testing"]);
        assert_eq!(loaded[0].root_fingerprints, vec!["a".repeat(64)]);
        assert!(loaded[0].trust_on_first_use);

        store.touch_repository("official").unwrap();
        assert!(store.repositories().unwrap()[0].last_synced_at.is_some());

        store
            .store_trusted_metadata("official", "root", 1, b"{}", None)
            .unwrap();
        let (version, bytes) = store.trusted_metadata("official", "root").unwrap().unwrap();
        assert_eq!(version, 1);
        assert_eq!(bytes, b"{}");

        store.remove_repository("official").unwrap();
        assert!(store.repositories().unwrap().is_empty());
        // Trusted metadata is removed with the repository (foreign key cascade).
        assert!(
            store
                .trusted_metadata("official", "root")
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            store.remove_repository("official"),
            Err(StateError::NotFound { .. })
        ));
    }

    #[test]
    fn integrity_check_passes_on_a_fresh_store() {
        let store = store();
        store.integrity_check().unwrap();
    }

    #[test]
    fn diagnostics_are_counted() {
        let store = store();
        store
            .record_diagnostic("warn", "net", "offline", None)
            .unwrap();
        let since = Utc::now() - chrono::Duration::minutes(5);
        assert_eq!(store.diagnostic_count_since(since).unwrap(), 1);
    }

    #[test]
    fn opening_a_file_store_persists_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/state.sqlite3");
        {
            let store = StateStore::open(&path).unwrap();
            let id = store
                .begin_operation(OperationKind::Build, Scope::User, "{}", true)
                .unwrap();
            store
                .finish_operation(id, OperationStatus::Succeeded, None)
                .unwrap();
        }
        let store = StateStore::open(&path).unwrap();
        let history = store.history(10).unwrap();
        assert_eq!(history.len(), 1);
        assert!(history[0].dry_run);
        assert_eq!(store.path(), path);
    }
}
