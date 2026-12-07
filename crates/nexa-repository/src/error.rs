//! Repository error taxonomy.

use std::path::PathBuf;

/// Failures from the repository layer.
#[derive(Debug, thiserror::Error)]
pub enum RepositoryError {
    /// The repository metadata could not be read from disk.
    #[error("cannot read {path}: {source}")]
    Io {
        /// Path concerned.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },

    /// The index is not valid JSON or does not match the schema.
    #[error("invalid repository metadata in {path}: {detail}")]
    InvalidIndex {
        /// Path concerned.
        path: PathBuf,
        /// Parser/validator detail.
        detail: String,
    },

    /// The index was produced by a newer Nexa than this build.
    #[error("repository {id} uses format {found}; this Nexa supports up to {supported}")]
    UnsupportedFormat {
        /// Repository id.
        id: String,
        /// Format found.
        found: u32,
        /// Highest supported format.
        supported: u32,
    },

    /// A requested package id does not exist.
    #[error("package `{0}` was not found in any enabled repository")]
    PackageNotFound(String),

    /// A requested package exists but not for this channel/system.
    #[error("`{id}` is not available for {system} in channel `{channel}`")]
    NotAvailable {
        /// Package id.
        id: String,
        /// Channel requested.
        channel: String,
        /// System requested.
        system: String,
    },

    /// A manifest's bytes do not match the digest in the index.
    #[error("manifest for `{id}` does not match the index digest")]
    ManifestMismatch {
        /// Package id.
        id: String,
    },

    /// The manifest itself failed validation.
    #[error("manifest for `{id}` is invalid: {source}")]
    Manifest {
        /// Package id.
        id: String,
        /// Manifest error.
        #[source]
        source: nexa_manifest::ManifestError,
    },

    /// Trust verification failed.
    #[error(transparent)]
    Security(#[from] nexa_security::SecurityError),

    /// Transport failure.
    #[error(transparent)]
    Network(#[from] nexa_network::NetworkError),

    /// The cache could not be used.
    #[error("metadata cache error at {path}: {detail}")]
    Cache {
        /// Cache path.
        path: PathBuf,
        /// Detail.
        detail: String,
    },

    /// The repository is structurally inconsistent (e.g. missing channel index).
    #[error("repository `{id}` is inconsistent: {detail}")]
    Inconsistent {
        /// Repository id.
        id: String,
        /// Detail.
        detail: String,
    },
}
