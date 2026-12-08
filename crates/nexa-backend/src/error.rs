//! Errors produced by backends and the process runner.

use std::path::PathBuf;
use std::time::Duration;

/// Result alias for backend operations.
pub type Result<T, E = BackendError> = std::result::Result<T, E>;

/// Everything that can go wrong below the transaction engine.
#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    /// The backend binary is not installed or not on `PATH`.
    #[error("backend executable `{binary}` was not found: {hint}")]
    NotInstalled {
        /// Executable that could not be found.
        binary: String,
        /// Actionable hint for the user.
        hint: String,
    },

    /// The backend is present but its version is not supported.
    #[error("unsupported {backend} version `{found}`; supported: {supported}")]
    UnsupportedVersion {
        /// Backend name.
        backend: String,
        /// Version reported by the backend.
        found: String,
        /// Human-readable constraint.
        supported: String,
    },

    /// A backend command ran and exited unsuccessfully.
    #[error("`{program}` failed with exit status {code}: {stderr}")]
    CommandFailed {
        /// Program that was executed.
        program: String,
        /// Arguments (already vectorised, never a shell string).
        args: Vec<String>,
        /// Exit code, or -1 if terminated by a signal.
        code: i32,
        /// Trimmed stderr tail.
        stderr: String,
    },

    /// A backend command exceeded its time budget and was killed.
    #[error("`{program}` did not finish within {timeout:?} and was terminated")]
    Timeout {
        /// Program that was executed.
        program: String,
        /// Time budget that elapsed.
        timeout: Duration,
    },

    /// The operation was cancelled by the user or by a signal.
    #[error("operation cancelled")]
    Cancelled,

    /// The backend produced output Nexa could not understand.
    #[error("could not parse {subject}: {detail}")]
    Parse {
        /// What was being parsed.
        subject: String,
        /// Parser diagnostic.
        detail: String,
    },

    /// The requested package, generation or store path does not exist.
    #[error("{kind} `{id}` not found")]
    NotFound {
        /// Entity kind (`package`, `generation`, `store path`).
        kind: &'static str,
        /// Identifier that was looked up.
        id: String,
    },

    /// The backend reports a broken or inconsistent state.
    #[error("inconsistent backend state: {0}")]
    Inconsistent(String),

    /// A native package reference names a backend that is not in use for the requested package.
    #[error("package `{package}` has no variant for backend `{backend}`")]
    NoVariant {
        /// Nexa package id.
        package: String,
        /// Backend that was asked for.
        backend: String,
    },

    /// The platform is not one any variant of the package can run on.
    #[error("package `{package}` supports none of {available}: {explanation}")]
    PlatformMismatch {
        /// Nexa package id.
        package: String,
        /// What this machine can run, e.g. `x86_64-linux/glibc/debian`.
        available: String,
        /// Which check failed, in the order the selection ran.
        explanation: String,
    },

    /// A filesystem or I/O error around the backend.
    #[error("i/o error at {path}: {source}")]
    Io {
        /// Path involved.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },

    /// The operation is valid for another backend but not this one.
    #[error("operation not supported by backend `{backend}`: {operation}")]
    Unsupported {
        /// Backend name.
        backend: &'static str,
        /// Operation description, including every missing capability.
        operation: &'static str,
    },

    /// An operation needs capabilities the backend does not have on this machine.
    #[error("backend `{backend}` is missing capabilities: {missing}")]
    MissingCapabilities {
        /// Backend name.
        backend: &'static str,
        /// Comma-separated capability names, in the documented order.
        missing: String,
    },

    /// The package manager's own database is locked or otherwise busy.
    #[error("`{backend}` is busy: {detail}")]
    Busy {
        /// Backend name.
        backend: &'static str,
        /// What the manager said, or what its lock file indicates.
        detail: String,
    },

    /// The process lacks the privilege the operation needs.
    #[error("{operation} needs root on this machine: {detail}")]
    PermissionDenied {
        /// Operation that was refused.
        operation: &'static str,
        /// Why, and what to do instead.
        detail: String,
    },
}

impl BackendError {
    /// Wrap an I/O error with the path it happened at.
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    /// Whether retrying the operation might succeed.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::Timeout { .. } | Self::Io { .. } | Self::Busy { .. }
        )
    }
}
