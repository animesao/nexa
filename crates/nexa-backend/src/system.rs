//! The contract for *system* package managers (apt, dnf, pacman, zypper, apk, xbps, portage).
//!
//! [`crate::PackageBackend`] is the artifact contract: it builds derivations and manages Nix
//! profiles, and it is what publishing and the NixOS module need. This trait is the much more
//! modest contract a distribution's own manager can satisfy: ask what is installed, install a
//! named package the distribution itself provides, remove it, and say honestly what else it can
//! and cannot do.
//!
//! Three invariants hold for every implementation:
//!
//! 1. Nothing is ever executed through a shell. Every command is argv, not a command line.
//! 2. Nothing is installed or removed without [`Confirmation::Confirmed`].
//! 3. A capability that is not advertised is not attempted; [`SystemBackend::require`] is how a
//!    caller refuses an operation *before* touching the machine.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::capability::{Capabilities, Capability};
use crate::error::{BackendError, Result};
use crate::model::ProgressSink;

/// What Nexa is allowed to do to the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmation {
    /// Only report what would happen.
    PlanOnly,
    /// The user asked for this explicitly.
    Confirmed,
}

impl Confirmation {
    /// Whether the operation may actually run.
    #[must_use]
    pub fn is_confirmed(self) -> bool {
        self == Self::Confirmed
    }
}

/// A package as a distribution's manager describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemPackage {
    /// The manager's own name for the package. This is *not* a Nexa id: `python3-requests` on
    /// Debian and `python-requests` on Fedora are different strings for the same software, which
    /// is exactly why a native reference names its backend.
    pub name: String,
    /// Version as the manager reports it, in the manager's own version scheme.
    pub version: Option<String>,
    /// Architecture the package was built for, when the manager reports one.
    pub architecture: Option<String>,
    /// One-line summary.
    pub summary: Option<String>,
    /// Whether it is currently installed, when known.
    pub installed: bool,
    /// Which repository it comes from, when the manager reports it.
    pub origin: Option<String>,
}

impl SystemPackage {
    /// A minimal record for a name the manager confirmed exists.
    #[must_use]
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: None,
            architecture: None,
            summary: None,
            installed: false,
            origin: None,
        }
    }
}

/// A request to change the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemRequest {
    /// Package names in the manager's own vocabulary.
    pub packages: Vec<String>,
    /// Never touch the machine; only report.
    pub confirmation: Confirmation,
}

impl SystemRequest {
    /// Ask for a change, unsupported by any consent yet.
    #[must_use]
    pub fn new(packages: Vec<String>, confirmation: Confirmation) -> Self {
        Self {
            packages,
            confirmation,
        }
    }
}

/// What a manager did, or would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemOutcome {
    /// Package names that were (or would be) installed.
    pub installed: Vec<String>,
    /// Package names that were (or would be) removed.
    pub removed: Vec<String>,
    /// Package names the manager said were already in the requested state.
    pub unchanged: Vec<String>,
    /// Whether anything was actually changed. Always false for [`Confirmation::PlanOnly`].
    pub applied: bool,
    /// Lines the manager printed that a human should see, already safe to print.
    pub messages: Vec<String>,
}

impl SystemOutcome {
    /// Nothing to do.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            installed: Vec::new(),
            removed: Vec::new(),
            unchanged: Vec::new(),
            applied: false,
            messages: Vec::new(),
        }
    }
}

/// Health of one backend on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthReport {
    /// Backend name.
    pub backend: String,
    /// Whether the backend can be used at all.
    pub usable: bool,
    /// Version of the primary tool.
    pub version: Option<String>,
    /// Whether the package database is currently locked by another process.
    pub locked: bool,
    /// Whether the process has the privilege the backend needs for changes.
    pub privileged: bool,
    /// Plain-language problems, one per line.
    pub problems: Vec<String>,
}

/// A system package manager, as Nexa sees it.
#[async_trait]
pub trait SystemBackend: Send + Sync + std::fmt::Debug {
    /// Stable name, matching [`crate::capability`]'s vocabulary (`apt`, `dnf`, …).
    fn name(&self) -> &'static str;

    /// What this backend can do on this machine.
    ///
    /// Answers may differ between machines: `dnf` on a system with no network cannot do
    /// [`Capability::OfflineOperations`]'s network half, and `nix` on a single-user install cannot
    /// do system-scope operations. The set is a *claim about this machine*, not a constant.
    fn capabilities(&self) -> Capabilities;

    /// Whether the backend's tools are present and answering.
    async fn detect(&self) -> Result<()>;

    /// Report health without changing anything.
    async fn health_check(&self) -> Result<HealthReport>;

    /// Refuse the operation when a capability is missing, naming all of them at once.
    ///
    /// # Errors
    /// [`BackendError::MissingCapabilities`] naming every capability that is absent, so a caller
    /// learns everything it lacks in one attempt.
    fn require(&self, needed: &[Capability]) -> Result<()> {
        let capabilities = self.capabilities();
        let missing = capabilities.missing(needed);
        if missing.is_empty() {
            return Ok(());
        }
        let all: Vec<&str> = missing.iter().map(|cap| cap.as_str()).collect();
        Err(BackendError::MissingCapabilities {
            backend: self.name(),
            missing: all.join(", "),
        })
    }

    /// Search the manager's metadata.
    ///
    /// # Errors
    /// [`BackendError::Unsupported`] without [`Capability::PackageSearch`].
    async fn search(&self, query: &str) -> Result<Vec<SystemPackage>>;

    /// Details for one package name.
    async fn info(&self, name: &str) -> Result<SystemPackage>;

    /// Packages the manager currently has installed.
    async fn list_installed(&self) -> Result<Vec<SystemPackage>>;

    /// Install packages by the manager's own names.
    async fn install(
        &self,
        request: &SystemRequest,
        sink: &dyn ProgressSink,
    ) -> Result<SystemOutcome>;

    /// Remove packages by the manager's own names.
    async fn remove(
        &self,
        request: &SystemRequest,
        sink: &dyn ProgressSink,
    ) -> Result<SystemOutcome>;

    /// Upgrade the named packages, or everything when `packages` is empty.
    async fn upgrade(
        &self,
        request: &SystemRequest,
        sink: &dyn ProgressSink,
    ) -> Result<SystemOutcome>;

    /// Verify installed packages' files.
    ///
    /// # Errors
    /// [`BackendError::Unsupported`] without [`Capability::PackageVerification`].
    async fn verify(&self, packages: &[String]) -> Result<Vec<String>>;

    /// Refresh the manager's metadata from its configured sources.
    async fn refresh_metadata(&self) -> Result<()>;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn confirmation_is_explicit() {
        assert!(Confirmation::Confirmed.is_confirmed());
        assert!(!Confirmation::PlanOnly.is_confirmed());
    }

    #[test]
    fn an_outcome_with_no_changes_is_inert() {
        let outcome = SystemOutcome::empty();
        assert!(!outcome.applied);
        assert!(outcome.installed.is_empty());
    }

    #[test]
    fn a_named_package_is_not_claimed_to_be_installed() {
        let package = SystemPackage::named("firefox-esr");
        assert!(!package.installed);
        assert_eq!(package.name, "firefox-esr");
    }

    #[test]
    fn every_capability_says_what_reaches_it() {
        // Half the rule from D-043: the table is complete and self-consistent, so "which method
        // backs this?" always has an answer — a name, or an explicit `None`.
        for capability in Capability::all() {
            let method = capability.method();
            if let Some(name) = method {
                assert!(
                    !name.is_empty(),
                    "{} names an empty method",
                    capability.as_str()
                );
            }
            // A limitation only makes sense where there is something to reach.
            if capability.limitation().is_some() {
                assert!(
                    method.is_some(),
                    "{} documents a limit of a method it does not name",
                    capability.as_str()
                );
            }
        }
        // The three that no `SystemBackend` method reaches, named so a future addition is a
        // deliberate choice rather than an oversight.
        let unreachable: Vec<&str> = Capability::all()
            .iter()
            .filter(|capability| capability.method().is_none())
            .map(|capability| capability.as_str())
            .collect();
        assert_eq!(
            unreachable,
            vec![
                "transaction_history",
                "rollback",
                "offline_operations",
                "system_generation_management"
            ]
        );
    }
}
