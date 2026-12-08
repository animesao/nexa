//! Resolver errors.

/// Everything that can prevent a plan from being produced.
#[derive(Debug, thiserror::Error)]
pub enum ResolverError {
    /// No repository provides the package.
    #[error("package `{0}` was not found in any enabled repository")]
    NotFound(String),

    /// The package exists but not for this system or channel.
    #[error("`{id}` has no version for {system} in channel `{channel}`")]
    Incompatible {
        /// Package id.
        id: String,
        /// System.
        system: String,
        /// Channel.
        channel: String,
    },

    /// No version satisfies the requirement.
    #[error("no version of `{id}` satisfies `{requirement}` (available: {available})")]
    NoMatchingVersion {
        /// Package id.
        id: String,
        /// Requirement text.
        requirement: String,
        /// Versions that exist.
        available: String,
    },

    /// A dependency cycle was detected.
    #[error("dependency cycle: {}", chain.join(" -> "))]
    Cycle {
        /// The cycle, starting and ending at the same package.
        chain: Vec<String>,
    },

    /// Two requested packages conflict.
    #[error("`{a}` conflicts with `{b}`")]
    Conflict {
        /// First package.
        a: String,
        /// Second package.
        b: String,
    },

    /// A package conflicts with something already installed.
    #[error("`{package}` conflicts with installed package `{installed}`")]
    InstalledConflict {
        /// Requested package.
        package: String,
        /// Installed package.
        installed: String,
    },

    /// A manifest is missing required reproducibility information.
    #[error("`{id}` is not reproducible: {reason}")]
    NotReproducible {
        /// Package id.
        id: String,
        /// Why.
        reason: String,
    },

    /// The repository layer failed.
    #[error(transparent)]
    Repository(#[from] nexa_repository::RepositoryError),

    /// A manifest failed to load or validate.
    #[error(transparent)]
    Manifest(#[from] nexa_manifest::ManifestError),

    /// The dependency chain is too deep; almost certainly a manifest error or an attack.
    #[error("dependency chain deeper than {0} levels")]
    TooDeep(usize),
}

impl ResolverError {
    /// Whether the user can fix this by naming a package or relaxing a requirement.
    #[must_use]
    pub fn is_user_error(&self) -> bool {
        matches!(
            self,
            Self::NotFound(_)
                | Self::Incompatible { .. }
                | Self::NoMatchingVersion { .. }
                | Self::Conflict { .. }
                | Self::InstalledConflict { .. }
        )
    }
}
