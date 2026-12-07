//! Reporting of disagreement between Nexa and reality.

/// One discrepancy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drift {
    /// Generations exist in the backend that the state store never recorded.
    UnrecordedGenerations {
        /// Profile path.
        profile: String,
        /// Generation numbers.
        generations: Vec<u64>,
    },
    /// A profile exists in the backend but is not registered locally.
    UnregisteredProfile {
        /// Profile path.
        profile: String,
    },
    /// A package is installed but was not installed by Nexa.
    ForeignPackage {
        /// Profile path.
        profile: String,
        /// Package name.
        package: String,
    },
}

impl Drift {
    /// Human sentence for `nexa doctor`.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::UnrecordedGenerations {
                profile,
                generations,
            } => format!(
                "profile {profile} has {} generation(s) Nexa did not record: {generations:?}",
                generations.len()
            ),
            Self::UnregisteredProfile { profile } => {
                format!("profile {profile} exists in the backend but not in Nexa's state")
            }
            Self::ForeignPackage { profile, package } => {
                format!("package {package} in {profile} was not installed by Nexa")
            }
        }
    }
}

/// Everything found in one reconciliation pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriftReport {
    /// Individual findings.
    pub drift: Vec<Drift>,
    /// Generation numbers present in the backend but unrecorded locally.
    pub missing_generations: Vec<u64>,
}

impl DriftReport {
    /// Whether anything is inconsistent.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.drift.is_empty()
    }
}
