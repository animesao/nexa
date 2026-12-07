//! Why a sync failed.
//!
//! Every variant is something a user can be told about without a stack trace: which repository,
//! which step, and what to do. The previous cache is untouched by all of them, which is why the
//! variants are about *refusal* rather than damage.

use std::path::PathBuf;

/// A failed sync.
#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    /// A file in the cache could not be read or written.
    #[error("cannot use {path}: {source}")]
    Io {
        /// Path concerned.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },

    /// The configured URL is not something Nexa will fetch.
    #[error("repository `{id}` has URL `{url}`: {detail}")]
    Url {
        /// Repository id.
        id: String,
        /// The URL as configured.
        url: String,
        /// Why it was refused or unparseable.
        detail: String,
    },

    /// The first root of trust could not be established.
    #[error("repository `{id}`: {source}")]
    Untrusted {
        /// Repository id.
        id: String,
        /// Which rule refused the root.
        #[source]
        source: nexa_repository::TrustRefusal,
    },

    /// The repository answered, but not with something this build can use.
    #[error(transparent)]
    Repository(#[from] nexa_repository::RepositoryError),

    /// Verification of the signed metadata failed.
    #[error(transparent)]
    Security(#[from] nexa_security::SecurityError),

    /// The network failed.
    #[error(transparent)]
    Network(#[from] nexa_network::NetworkError),

    /// The repository promises something it does not deliver.
    #[error("repository `{id}`: {detail}")]
    Inconsistent {
        /// Repository id.
        id: String,
        /// What did not add up.
        detail: String,
    },

    /// The user asked for something Nexa will not do.
    #[error("refusing to sync `{id}`: {detail}")]
    Refused {
        /// Repository id.
        id: String,
        /// Why.
        detail: String,
    },

    /// Offline mode was requested but there is nothing to read.
    #[error("repository `{id}` has no verified local copy; run `nexa sync {id}` while online")]
    OfflineMissing {
        /// Repository id.
        id: String,
    },

    /// Offline mode was requested and the local copy has expired.
    ///
    /// The copy is not deleted: it is the last thing that verified, and an offline user may still
    /// want to read it. It is refused for *new* work, exactly as a stale `apt` index is.
    #[error(
        "the local copy of `{id}` expired at {expired}; run `nexa sync {id}` while online, or \
         pass --allow-expired to read it anyway"
    )]
    OfflineExpired {
        /// Repository id.
        id: String,
        /// When the signed metadata it was built from stopped being valid.
        expired: chrono::DateTime<chrono::Utc>,
    },

    /// The state store could not record the new trust state.
    #[error(transparent)]
    State(#[from] nexa_state::StateError),

    /// A stored record could not be read.
    #[error("the sync record in {path} is unreadable: {detail}")]
    Record {
        /// Path concerned.
        path: PathBuf,
        /// Detail.
        detail: String,
    },
}

impl SyncError {
    /// Helper for building an [`SyncError::Io`] closure.
    pub(crate) fn io(path: &std::path::Path) -> impl FnOnce(std::io::Error) -> Self + '_ {
        move |source| Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}
