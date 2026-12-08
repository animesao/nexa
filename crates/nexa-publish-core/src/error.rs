//! Errors the publishing pipeline can raise.

use std::path::PathBuf;

/// Why a publication was refused or failed.
#[derive(Debug, thiserror::Error)]
pub enum PublishError {
    /// The manifest is structurally invalid.
    #[error("manifest is invalid: {0}")]
    Manifest(String),

    /// The manifest is valid but fails a publication requirement.
    #[error("package `{id}` cannot be published: {reason}")]
    Refused {
        /// Package id.
        id: String,
        /// Which requirement failed.
        reason: String,
    },

    /// A version is already published with different content.
    #[error(
        "`{id}` {version} is already published to `{channel}` with different content; \
         refusing to replace a published version"
    )]
    AlreadyPublished {
        /// Package id.
        id: String,
        /// Version.
        version: String,
        /// Channel.
        channel: String,
    },

    /// A publication was attempted without a build of the exact bytes being published.
    #[error(
        "`{id}` {version} has no build of these manifest bytes; run `nexa publish build` after the \
         last edit, and publish what was built"
    )]
    BuildUnbound {
        /// Package id.
        id: String,
        /// Version.
        version: String,
    },

    /// The package is not present where the operation needs it.
    #[error("`{id}` {version} is not published to `{channel}`")]
    NotPublished {
        /// Package id.
        id: String,
        /// Version.
        version: String,
        /// Channel.
        channel: String,
    },

    /// A repository on disk is missing a file the pipeline expected.
    #[error("{path} is missing: {what}")]
    Missing {
        /// Path that does not exist.
        path: PathBuf,
        /// What it should have contained.
        what: String,
    },

    /// Signing or key handling failed.
    #[error(transparent)]
    Signing(#[from] nexa_signing::SigningError),

    /// A repository operation failed.
    #[error(transparent)]
    Repository(#[from] nexa_repository::RepositoryError),

    /// A manifest error.
    #[error(transparent)]
    ManifestError(#[from] nexa_manifest::ManifestError),

    /// A digest could not be computed or checked.
    #[error(transparent)]
    Security(#[from] nexa_security::error::SecurityError),

    /// Building the package failed.
    #[error("build of `{id}` failed: {detail}")]
    Build {
        /// Package id.
        id: String,
        /// Why.
        detail: String,
    },

    /// I/O failure.
    #[error("io error at {path}: {source}")]
    Io {
        /// Path involved.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },

    /// Serialisation failure.
    #[error("cannot serialise {what}: {detail}")]
    Encode {
        /// What was being written.
        what: &'static str,
        /// Why it failed.
        detail: String,
    },
}

impl PublishError {
    /// Whether the operator can fix this by changing input, rather than a bug or transient fault.
    #[must_use]
    pub fn is_operator_error(&self) -> bool {
        matches!(
            self,
            Self::Manifest(_)
                | Self::Refused { .. }
                | Self::AlreadyPublished { .. }
                | Self::BuildUnbound { .. }
                | Self::NotPublished { .. }
                | Self::Missing { .. }
        )
    }
}

pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> PublishError {
    let path = path.into();
    move |source| PublishError::Io { path, source }
}
