//! Nix backend for Nexa.
//!
//! Everything Nix-specific lives here. The rest of Nexa sees only
//! [`nexa_backend::PackageBackend`].
//!
//! ```
//! use nexa_backend::PackageBackend as _;
//! use nexa_backend_nix::{NixBackend, NixConfig};
//!
//! let config = NixConfig::default();
//! let backend = NixBackend::new(config);
//! // `name` comes from the trait, so it has to be in scope.
//! assert_eq!(backend.name(), "nix");
//! ```

#![deny(missing_docs)]
#![forbid(unsafe_code)]

mod commands;
mod eval;
mod installable;
mod parse;
mod version;

pub use commands::NixBackend;
pub use installable::Installable;
pub use version::{MIN_NIX_VERSION, NixVersion};

/// Configuration of the adapter.
#[derive(Debug, Clone)]
pub struct NixConfig {
    /// Path or name of the `nix` executable.
    pub binary: String,
    /// Experimental features Nexa requires, always passed explicitly.
    pub experimental_features: Vec<String>,
    /// Per-command timeout.
    pub command_timeout: std::time::Duration,
    /// Timeout for evaluation-only commands (usually shorter than builds).
    pub eval_timeout: std::time::Duration,
    /// Optional store directory override (`--store`), mostly for tests.
    pub store_dir: Option<String>,
    /// Extra substituters passed as `--option extra-substituters`.
    pub extra_substituters: Vec<String>,
}

impl Default for NixConfig {
    fn default() -> Self {
        Self {
            binary: "nix".to_string(),
            experimental_features: vec!["nix-command".to_string(), "flakes".to_string()],
            command_timeout: std::time::Duration::from_secs(60 * 60),
            eval_timeout: std::time::Duration::from_secs(120),
            store_dir: None,
            extra_substituters: Vec::new(),
        }
    }
}
