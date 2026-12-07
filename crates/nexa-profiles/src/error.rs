//! Profile errors.

use std::path::PathBuf;

/// Failures from profile handling.
#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    /// The profile name is not acceptable.
    #[error("invalid profile name `{name}`: {reason}")]
    InvalidName {
        /// Name as given.
        name: String,
        /// Why it was rejected.
        reason: String,
    },

    /// The profile does not exist in the backend.
    #[error("profile `{0}` does not exist")]
    NotFound(String),

    /// The backend refused or failed.
    #[error(transparent)]
    Backend(#[from] nexa_backend::BackendError),

    /// The state store failed.
    #[error(transparent)]
    State(#[from] nexa_state::StateError),

    /// An operation that needs a user profile was asked for a system one.
    #[error("`{0}` is a system profile; use the system scope explicitly")]
    SystemScopeRequired(String),

    /// Directory creation failed.
    #[error("cannot prepare {path}: {source}")]
    Io {
        /// Path concerned.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
}
