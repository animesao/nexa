//! Local state for Nexa: history, cached metadata and diagnostics.
//!
//! The database is deliberately *not* a source of truth about installed software; the
//! backend is. It is safe to delete: `nexa doctor --rebuild-state` reconstructs it from the
//! backend and the repositories.
//!
//! ```
//! # use nexa_state::{StateStore, OperationKind, Scope};
//! # fn demo() -> Result<(), nexa_state::StateError> {
//! let store = StateStore::open_in_memory()?;
//! let op = store.begin_operation(OperationKind::Install, Scope::User, "{}", false)?;
//! store.finish_operation(op, nexa_state::OperationStatus::Succeeded, None)?;
//! assert_eq!(store.history(10)?.len(), 1);
//! # Ok(())
//! # }
//! ```

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod error;
pub mod history;
pub mod migrations;
pub mod ownership;
pub mod schema;
pub mod store;

pub use error::StateError;
pub use history::{
    HistoryEntry, OperationItem, OperationKind, OperationStatus, RepositoryRecord, RepositoryTrust,
    Scope, StoredOperation,
};
pub use migrations::{LATEST_SCHEMA, apply_migrations, schema_version};
pub use ownership::{
    InstallRecord, Ownership, RemovalRecord, classify, classify_one, still_installed,
};
pub use store::StateStore;
