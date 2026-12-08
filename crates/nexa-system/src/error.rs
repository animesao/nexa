//! Why a system operation was refused.
//!
//! Every variant means "nothing was changed". That is the contract of this crate: it reads the
//! system, describes what it would do, and refuses anything it cannot describe or justify.

use std::path::PathBuf;

/// A refused or failed system operation.
#[derive(Debug, thiserror::Error)]
pub enum SystemError {
    /// The system generation directory could not be read.
    #[error("cannot read {path}: {source}")]
    Io {
        /// Path concerned.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },

    /// This is not a NixOS system, or the layout is different from the one Nexa knows.
    #[error("this machine does not look like a NixOS system: {detail}")]
    NotNixOs {
        /// What was expected and not found.
        detail: String,
    },

    /// A declaration file could not be parsed.
    #[error("{path} is not a valid Nexa declaration: {detail}")]
    Declaration {
        /// File concerned.
        path: PathBuf,
        /// Parser detail.
        detail: String,
    },

    /// A declaration asks for something Nexa will not do.
    #[error("refusing {operation}: {detail}")]
    Refused {
        /// The operation that was refused.
        operation: String,
        /// Why.
        detail: String,
    },

    /// Reconfiguration was requested without the explicit confirmation it requires.
    #[error(
        "`nexa system rebuild` changes your running system; re-run with --apply after reading \
         `nexa system plan`, or with --switch to also make it the boot default"
    )]
    ConfirmationRequired,

    /// A generation reference does not exist.
    #[error("generation {generation} does not exist (available: {available})")]
    NoSuchGeneration {
        /// The generation asked for.
        generation: u64,
        /// What does exist, newest first.
        available: String,
    },
}
