//! State store errors.

use std::path::PathBuf;

/// Failures from the state store.
#[derive(Debug, thiserror::Error)]
pub enum StateError {
    /// The database could not be opened or written.
    #[error("database error at {path}: {source}")]
    Database {
        /// Database file.
        path: PathBuf,
        /// Underlying SQLite error.
        #[source]
        source: rusqlite::Error,
    },

    /// The database was written by a newer Nexa.
    #[error("database schema {found} is newer than this Nexa supports ({supported}); upgrade nexa")]
    SchemaTooNew {
        /// Version found.
        found: i64,
        /// Version supported.
        supported: i64,
    },

    /// A migration failed; the store is left at its previous version.
    #[error("migration to version {version} failed: {detail}")]
    Migration {
        /// Target version.
        version: i64,
        /// Detail.
        detail: String,
    },

    /// Integrity check reported damage.
    #[error("database integrity check failed: {detail}")]
    Corrupt {
        /// Report from `PRAGMA integrity_check`.
        detail: String,
    },

    /// A record referenced by the caller does not exist.
    #[error("{entity} {id} does not exist")]
    NotFound {
        /// Entity kind.
        entity: &'static str,
        /// Identifier.
        id: String,
    },

    /// A value read back from the database could not be decoded.
    #[error("could not decode {field} from the database: {detail}")]
    Decode {
        /// Column or payload.
        field: &'static str,
        /// Detail.
        detail: String,
    },
}

impl StateError {
    pub(crate) fn db(path: &std::path::Path, source: rusqlite::Error) -> Self {
        Self::Database {
            path: path.to_path_buf(),
            source,
        }
    }
}
