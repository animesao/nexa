//! Errors raised by the signing side.

use std::path::PathBuf;

/// Every way key handling or signing can fail.
#[derive(Debug, thiserror::Error)]
pub enum SigningError {
    /// A key file could not be read, written, or parsed.
    #[error("key `{role}` at {path}: {detail}")]
    Key {
        /// Role the key is meant for.
        role: String,
        /// File involved.
        path: PathBuf,
        /// Problem description.
        detail: String,
    },

    /// A key directory is missing the key for a required role.
    #[error("no key for role `{role}` in {dir}")]
    MissingKey {
        /// Role that has no key.
        role: String,
        /// Directory that was searched.
        dir: PathBuf,
    },

    /// The key directory is unsafe to use for this operation.
    #[error("unsafe key location: {detail}")]
    UnsafeKeyLocation {
        /// Why it was refused.
        detail: String,
    },

    /// A secret-bearing file is readable by other users.
    #[error(
        "key file {path} is mode {mode:o}; secret key files must not be group- or world-readable"
    )]
    InsecurePermissions {
        /// File that is too permissive.
        path: PathBuf,
        /// Observed mode bits.
        mode: u32,
    },

    /// Two keys claim the same id, or a role has more keys than its threshold allows.
    #[error("key set is inconsistent: {0}")]
    KeySet(String),

    /// Metadata could not be assembled into a consistent chain.
    #[error("metadata assembly failed: {0}")]
    Assembly(String),

    /// The declared root of trust does not cover the key that is meant to sign.
    #[error("role `{role}` does not trust key `{keyid}`")]
    NotTrusted {
        /// Role being signed.
        role: String,
        /// Key attempting to sign.
        keyid: String,
    },

    /// Verification of freshly produced metadata failed, so it is not published.
    #[error("self-verification of freshly signed metadata failed: {0}")]
    SelfVerification(String),

    /// A filesystem operation failed.
    #[error("io error at {path}: {source}")]
    Io {
        /// Path involved.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },

    /// A manifest or index was rejected before signing.
    #[error("invalid input: {0}")]
    Invalid(String),
}

impl SigningError {
    /// Whether the operation is refused for a reason the operator can fix by changing input.
    #[must_use]
    pub fn is_operator_error(&self) -> bool {
        matches!(
            self,
            Self::MissingKey { .. }
                | Self::UnsafeKeyLocation { .. }
                | Self::InsecurePermissions { .. }
                | Self::NotTrusted { .. }
                | Self::Invalid(_)
                | Self::KeySet(_)
        )
    }
}

/// Convenience constructor for an I/O failure at a known path.
pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> SigningError {
    let path = path.into();
    move |source| SigningError::Io { path, source }
}
