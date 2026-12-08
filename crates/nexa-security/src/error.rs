//! Security error taxonomy.

use std::path::PathBuf;

/// Every way a trust check can fail.
#[derive(Debug, thiserror::Error)]
pub enum SecurityError {
    /// A digest did not match the expected value.
    #[error("digest mismatch for {subject}: expected {expected}, got {actual}")]
    DigestMismatch {
        /// What was checked (file, metadata role, artefact).
        subject: String,
        /// Expected digest.
        expected: String,
        /// Observed digest.
        actual: String,
    },

    /// A digest string could not be parsed.
    #[error("malformed digest `{0}`: expected `sha256-<base64>` or `sha256:<hex>`")]
    DigestSyntax(String),

    /// The hash algorithm is not supported by this build.
    #[error("unsupported hash algorithm `{0}`; only sha256 is accepted")]
    UnsupportedAlgorithm(String),

    /// A signature did not verify.
    #[error("signature by key {keyid} over {subject} is invalid")]
    InvalidSignature {
        /// Key id that produced the signature.
        keyid: String,
        /// What was signed.
        subject: String,
    },

    /// A key is unknown to the trust root.
    #[error("key {0} is not trusted for this role")]
    UnknownKey(String),

    /// Too few valid signatures for a role.
    #[error("role {role} requires {required} signature(s) but only {valid} verified")]
    ThresholdNotMet {
        /// Role name.
        role: String,
        /// Required signature count.
        required: u32,
        /// Verified signature count.
        valid: u32,
    },

    /// Metadata has expired.
    #[error("{role} metadata expired at {expires}")]
    Expired {
        /// Role name.
        role: String,
        /// Expiry timestamp.
        expires: chrono::DateTime<chrono::Utc>,
    },

    /// Metadata is newer than the version already trusted.
    #[error(
        "{role} rollback: offered version {offered} is not newer than trusted version {trusted}"
    )]
    Rollback {
        /// Role name.
        role: String,
        /// Version offered by the repository.
        offered: u64,
        /// Version already trusted locally.
        trusted: u64,
    },

    /// Metadata is inconsistent with what another role promised.
    #[error("{role} does not match the version/hash promised by its parent role")]
    Inconsistent {
        /// Role name.
        role: String,
    },

    /// An archive entry would escape the extraction root or is otherwise unsafe.
    #[error("unsafe archive entry `{path}`: {reason}")]
    UnsafeArchiveEntry {
        /// Entry path as recorded in the archive.
        path: String,
        /// Why it was rejected.
        reason: String,
    },

    /// An archive is structurally invalid or truncated.
    #[error("invalid archive: {0}")]
    MalformedArchive(String),

    /// A declared size limit was exceeded.
    #[error("limit exceeded: {what} ({actual} > {limit})")]
    LimitExceeded {
        /// What hit the limit.
        what: &'static str,
        /// Observed value.
        actual: u64,
        /// Allowed value.
        limit: u64,
    },

    /// A key file could not be read or parsed.
    #[error("key material error at {path}: {detail}")]
    KeyMaterial {
        /// Path of the key.
        path: PathBuf,
        /// Problem description.
        detail: String,
    },

    /// The trust policy rejected a repository or channel.
    #[error("policy violation: {0}")]
    Policy(String),

    /// Serialisation or I/O failure while handling metadata.
    #[error("metadata error: {0}")]
    Metadata(String),
}

impl SecurityError {
    /// Whether a retry could plausibly succeed (e.g. expired metadata may be refreshed).
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Expired { .. } | Self::Inconsistent { .. })
    }
}
