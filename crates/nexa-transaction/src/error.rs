//! Failures of the transaction engine.

use nexa_backend::BackendError;
use nexa_repository::RepositoryError;
use nexa_state::StateError;

/// Anything that can stop a transaction.
///
/// Every variant is recoverable in the sense that matters: the profile is either still on its
/// previous generation or on a complete new one. A transaction never reports success for a
/// partially applied change.
#[derive(Debug, thiserror::Error)]
pub enum TransactionError {
    /// The operation was cancelled before its mutating step.
    #[error("operation cancelled before any change was applied")]
    Cancelled,

    /// The state store could not record the operation.
    #[error(transparent)]
    State(#[from] StateError),

    /// The backend refused or failed a step.
    #[error(transparent)]
    Backend(#[from] BackendError),

    /// The building recipe for a planned package could not be obtained.
    #[error("no build recipe for `{id}`: {detail}")]
    Recipe {
        /// Package id.
        id: String,
        /// Why the recipe is unavailable.
        detail: String,
    },

    /// The repository failed while loading a manifest.
    #[error(transparent)]
    Repository(#[from] RepositoryError),

    /// The plan cannot be applied against the profile as it is now.
    #[error("{detail}")]
    StalePlan {
        /// Explanation, including what changed.
        detail: String,
    },

    /// A step finished without producing a store path, which makes the plan unusable.
    #[error("`{id}` built successfully but produced no output path")]
    NoOutput {
        /// Package id.
        id: String,
    },
}

impl TransactionError {
    /// Whether the message is meant for the user as-is, rather than being an internal fault.
    #[must_use]
    pub fn is_user_error(&self) -> bool {
        match self {
            Self::Cancelled
            | Self::Recipe { .. }
            | Self::StalePlan { .. }
            | Self::NoOutput { .. } => true,
            Self::State(_) | Self::Repository(_) => false,
            Self::Backend(error) => matches!(
                error,
                BackendError::NotInstalled { .. }
                    | BackendError::UnsupportedVersion { .. }
                    | BackendError::MissingCapabilities { .. }
                    | BackendError::NotFound { .. }
                    | BackendError::Cancelled
            ),
        }
    }
}
