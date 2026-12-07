//! Manifest error type.

use crate::diagnostic::Diagnostic;

/// Errors raised while loading or validating a manifest.
#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    /// The file could not be read.
    #[error("cannot read manifest at {path}: {source}")]
    Io {
        /// Manifest path.
        path: std::path::PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },

    /// The document is not valid TOML.
    #[error("manifest is not valid TOML: {0}")]
    Syntax(#[from] toml::de::Error),

    /// The document is TOML but does not match the manifest structure.
    #[error("manifest structure is invalid: {0}")]
    Structure(String),

    /// The schema version is unknown or newer than this build supports.
    #[error(
        "unsupported manifest schema {found}; this Nexa supports schema {supported}"
    )]
    Schema {
        /// Version found in the manifest.
        found: u32,
        /// Highest version this build understands.
        supported: u32,
    },

    /// Validation found at least one error-level diagnostic.
    #[error("manifest failed validation with {} error(s)", diagnostics.iter().filter(|d| d.severity == crate::diagnostic::Severity::Error).count())]
    Invalid {
        /// All diagnostics produced, in document order.
        diagnostics: Vec<Diagnostic>,
    },
}

impl ManifestError {
    /// Diagnostics attached to this error, if any.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        match self {
            Self::Invalid { diagnostics } => diagnostics,
            _ => &[],
        }
    }
}
