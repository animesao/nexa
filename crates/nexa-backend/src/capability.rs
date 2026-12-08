//! What a backend can actually do.
//!
//! The rule this module enforces: a backend that cannot do something says so, and the CLI reports
//! it instead of failing later with a confusing error. `apt` has no rollback; `pacman` has no
//! repository-signing model Nexa can drive; `snap` cannot verify a package's files. None of those
//! is a defect — pretending otherwise would be.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// One thing a backend may or may not be able to do.
///
/// The names are the JSON names, and they are part of the CLI contract: `nexa backend info --json`
/// prints exactly these strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Search the backend's own metadata for packages.
    PackageSearch,
    /// Read metadata for one package.
    PackageInfo,
    /// Install packages.
    PackageInstall,
    /// Remove packages.
    PackageRemove,
    /// Upgrade packages, or everything.
    PackageUpgrade,
    /// Check that installed package files are intact.
    PackageVerification,
    /// Report a history of changes the *backend* recorded.
    TransactionHistory,
    /// Return to an earlier state after a change.
    Rollback,
    /// Add, remove or refresh package sources.
    RepositoryManagement,
    /// Do useful work with no network access.
    OfflineOperations,
    /// Manage whole-system generations (NixOS-style).
    SystemGenerationManagement,
    /// Report what a change would do without doing it.
    DryRun,
}

impl Capability {
    /// Machine name, as used in JSON.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PackageSearch => "package_search",
            Self::PackageInfo => "package_info",
            Self::PackageInstall => "package_install",
            Self::PackageRemove => "package_remove",
            Self::PackageUpgrade => "package_upgrade",
            Self::PackageVerification => "package_verification",
            Self::TransactionHistory => "transaction_history",
            Self::Rollback => "rollback",
            Self::RepositoryManagement => "repository_management",
            Self::OfflineOperations => "offline_operations",
            Self::SystemGenerationManagement => "system_generation_management",
            Self::DryRun => "dry_run",
        }
    }

    /// One sentence a user can understand, used by `nexa backend info`.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::PackageSearch => "search the package sources",
            Self::PackageInfo => "show one package's details",
            Self::PackageInstall => "install packages",
            Self::PackageRemove => "remove packages",
            Self::PackageUpgrade => "upgrade packages",
            Self::PackageVerification => "check that installed files are intact",
            Self::TransactionHistory => "read the package manager's own history",
            Self::Rollback => "undo a change",
            Self::RepositoryManagement => "add or remove package sources",
            Self::OfflineOperations => "work without network access",
            Self::SystemGenerationManagement => "manage system generations",
            Self::DryRun => "preview a change without making it",
        }
    }

    /// The `SystemBackend` method that performs this capability, or `None` when nothing does.
    ///
    /// This is the rule from D-043 and D-046 made mechanical: a capability that no method reaches
    /// is a promise the backend cannot keep, and `nexa backend info --json` would print it. The
    /// names are the trait method names in [`crate::system::SystemBackend`], because that is what a
    /// reader of the JSON would have to call to get the behaviour.
    ///
    /// `None` is not a defect in the enum — `rollback` is meaningful for the Nix backend, which
    /// implements the *artefact* contract instead — it means "not reachable through
    /// `SystemBackend`", and a backend claiming such a capability is refused by the test that
    /// uses this table (see `capabilities_are_backed_by_a_method`).
    #[must_use]
    pub fn method(self) -> Option<&'static str> {
        match self {
            Self::PackageSearch => Some("search"),
            Self::PackageInfo => Some("info"),
            Self::PackageInstall => Some("install"),
            Self::PackageRemove => Some("remove"),
            Self::PackageUpgrade => Some("upgrade"),
            Self::PackageVerification => Some("verify"),
            Self::TransactionHistory => None,
            Self::Rollback => None,
            Self::RepositoryManagement => Some("refresh_metadata"),
            Self::OfflineOperations => None,
            Self::SystemGenerationManagement => None,
            Self::DryRun => Some("install with Confirmation::PlanOnly"),
        }
    }

    /// What the capability does *not* promise, where that is narrower than the name suggests.
    ///
    /// Printed by `nexa backend info`, because a capability whose limit is undocumented is read as
    /// a wider promise than it is. `None` means "the name is the whole story".
    #[must_use]
    pub fn limitation(self) -> Option<&'static str> {
        match self {
            Self::RepositoryManagement => Some(
                "refreshes the configured metadata; it never adds, removes or edits a repository",
            ),
            Self::DryRun => Some(
                "uses the manager's own simulation flag; a manager without one is refused rather \
                 than guessed at",
            ),
            _ => None,
        }
    }

    /// Every capability, in the order the docs and JSON list them.
    #[must_use]
    pub fn all() -> &'static [Self] {
        &[
            Self::PackageSearch,
            Self::PackageInfo,
            Self::PackageInstall,
            Self::PackageRemove,
            Self::PackageUpgrade,
            Self::PackageVerification,
            Self::TransactionHistory,
            Self::Rollback,
            Self::RepositoryManagement,
            Self::OfflineOperations,
            Self::SystemGenerationManagement,
            Self::DryRun,
        ]
    }

    /// Parse a capability name (from JSON, a config file or a test).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        Self::all().iter().copied().find(|cap| cap.as_str() == raw)
    }
}

impl std::fmt::Display for Capability {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A set of capabilities, serialised as a sorted array so the JSON is stable and diffable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Capabilities(BTreeSet<Capability>);

impl Capabilities {
    /// The empty set: a backend that can do nothing is a legitimate answer.
    #[must_use]
    pub fn none() -> Self {
        Self(BTreeSet::new())
    }

    /// Build from any iterator of capabilities.
    #[must_use]
    pub fn from_iter_caps(iter: impl IntoIterator<Item = Capability>) -> Self {
        Self(iter.into_iter().collect())
    }

    /// Add one capability (builder style).
    #[must_use]
    pub fn with(mut self, capability: Capability) -> Self {
        self.0.insert(capability);
        self
    }

    /// Whether the backend claims this capability.
    #[must_use]
    pub fn has(&self, capability: Capability) -> bool {
        self.0.contains(&capability)
    }

    /// Sorted iteration, which is the JSON order.
    pub fn iter(&self) -> impl Iterator<Item = Capability> + '_ {
        self.0.iter().copied()
    }

    /// How many capabilities are present.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether nothing is supported.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Capabilities in `required` that are missing, in the order `required` lists them.
    ///
    /// Callers use this to refuse an operation before running anything, naming every missing
    /// capability at once rather than one per attempt.
    #[must_use]
    pub fn missing(&self, required: &[Capability]) -> Vec<Capability> {
        required
            .iter()
            .copied()
            .filter(|cap| !self.has(*cap))
            .collect()
    }

    /// Machine names, in sorted order, for JSON.
    #[must_use]
    pub fn names(&self) -> Vec<&'static str> {
        self.0.iter().map(|cap| cap.as_str()).collect()
    }
}

impl FromIterator<Capability> for Capabilities {
    fn from_iter<I: IntoIterator<Item = Capability>>(iter: I) -> Self {
        Self::from_iter_caps(iter)
    }
}

impl std::fmt::Display for Capabilities {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0.is_empty() {
            return f.write_str("none");
        }
        f.write_str(&self.names().join(", "))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn every_capability_has_a_stable_name_that_parses_back() {
        for capability in Capability::all() {
            assert_eq!(Capability::parse(capability.as_str()), Some(*capability));
            // The names are snake_case, which is what the documentation says.
            assert!(!capability.as_str().contains('-'));
        }
    }

    #[test]
    fn json_is_a_sorted_array_of_names() {
        let caps =
            Capabilities::from_iter_caps([Capability::PackageRemove, Capability::PackageInstall]);
        let json = serde_json::to_string(&caps).unwrap();
        assert_eq!(json, r#"["package_install","package_remove"]"#);
        let back: Capabilities = serde_json::from_str(&json).unwrap();
        assert_eq!(back, caps);
    }

    #[test]
    fn missing_names_every_absent_capability_in_the_order_asked() {
        let caps = Capabilities::from_iter_caps([Capability::PackageSearch]);
        let missing = caps.missing(&[
            Capability::PackageSearch,
            Capability::Rollback,
            Capability::PackageInstall,
        ]);
        assert_eq!(
            missing,
            vec![Capability::Rollback, Capability::PackageInstall]
        );
    }

    #[test]
    fn an_empty_set_is_reported_as_none() {
        let caps = Capabilities::none();
        assert!(caps.is_empty());
        assert_eq!(caps.to_string(), "none");
        assert_eq!(
            caps.missing(&[Capability::PackageSearch]),
            vec![Capability::PackageSearch]
        );
    }

    #[test]
    fn unknown_names_are_rejected_rather_than_guessed() {
        assert_eq!(Capability::parse("package_install_telepathy"), None);
        assert_eq!(Capability::parse(""), None);
    }
}
