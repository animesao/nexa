//! History domain types.

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Whether an operation touched a user profile or the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// User profile; never needs root.
    User,
    /// System configuration; always planned and confirmed.
    System,
}

impl Scope {
    /// Database representation.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::System => "system",
        }
    }

    /// Parse from the database.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "user" => Some(Self::User),
            "system" => Some(Self::System),
            _ => None,
        }
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Kind of recorded operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OperationKind {
    /// Install packages.
    Install,
    /// Remove packages.
    Remove,
    /// Upgrade packages.
    Upgrade,
    /// Roll a profile back to a previous generation.
    Rollback,
    /// Refresh repository metadata.
    Sync,
    /// Verify store integrity.
    Verify,
    /// Garbage-collect unreachable store paths.
    Clean,
    /// Register a repository.
    RepoAdd,
    /// Remove a repository.
    RepoRemove,
    /// Build without installing.
    Build,
    /// Publish a package into a repository.
    Publish,
}

impl OperationKind {
    /// Database representation.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Remove => "remove",
            Self::Upgrade => "upgrade",
            Self::Rollback => "rollback",
            Self::Sync => "sync",
            Self::Verify => "verify",
            Self::Clean => "clean",
            Self::RepoAdd => "repo-add",
            Self::RepoRemove => "repo-remove",
            Self::Build => "build",
            Self::Publish => "publish",
        }
    }

    /// Parse from the database.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "install" => Self::Install,
            "remove" => Self::Remove,
            "upgrade" => Self::Upgrade,
            "rollback" => Self::Rollback,
            "sync" => Self::Sync,
            "verify" => Self::Verify,
            "clean" => Self::Clean,
            "repo-add" => Self::RepoAdd,
            "repo-remove" => Self::RepoRemove,
            "build" => Self::Build,
            "publish" => Self::Publish,
            _ => return None,
        })
    }
}

impl fmt::Display for OperationKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for OperationKind {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or_else(|| format!("unknown operation `{s}`"))
    }
}

/// Lifecycle of an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OperationStatus {
    /// Started, not finished.
    Running,
    /// Completed successfully.
    Succeeded,
    /// Failed; the profile was left as it was.
    Failed,
    /// Interrupted by the user.
    Cancelled,
    /// Found unfinished at startup and reconciled with the backend.
    Recovered,
    /// The backend ran but did not confirm the outcome.
    ///
    /// Distinct from [`Self::Failed`] on purpose: a manager that exited zero while the package it
    /// was asked about never appeared in its own listing may or may not have installed something.
    /// `nexa verify` is the command that settles it, and the ledger must not pre-empt it in either
    /// direction.
    Ambiguous,
}

impl OperationStatus {
    /// Database representation.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Recovered => "recovered",
            Self::Ambiguous => "ambiguous",
        }
    }

    /// Parse from the database.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            "recovered" => Self::Recovered,
            "ambiguous" => Self::Ambiguous,
            _ => return None,
        })
    }

    /// Whether the operation is finished.
    #[must_use]
    pub fn is_terminal(self) -> bool {
        self != Self::Running
    }
}

impl fmt::Display for OperationStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One row of `nexa history`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    /// Operation id.
    pub id: i64,
    /// Operation kind.
    pub kind: OperationKind,
    /// Scope.
    pub scope: Scope,
    /// Status.
    pub status: OperationStatus,
    /// Start time.
    pub started_at: DateTime<Utc>,
    /// End time, if finished.
    pub finished_at: Option<DateTime<Utc>>,
    /// Profile operated on.
    pub profile: Option<String>,
    /// Generation before the operation.
    pub generation_before: Option<u64>,
    /// Generation after the operation.
    pub generation_after: Option<u64>,
    /// Whether this was a dry run.
    pub dry_run: bool,
}

impl HistoryEntry {
    /// Duration of the operation, if finished.
    #[must_use]
    pub fn duration(&self) -> Option<chrono::Duration> {
        self.finished_at.map(|end| end - self.started_at)
    }
}

/// A stored operation including its plan and error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredOperation {
    /// Summary row.
    pub entry: HistoryEntry,
    /// Serialised plan (JSON).
    pub plan_json: String,
    /// Error text, for failed operations.
    pub error: Option<String>,
    /// Items of the plan with their individual status.
    pub items: Vec<OperationItem>,
}

/// One package touched by an operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationItem {
    /// Package id.
    pub package_id: String,
    /// Version, when known.
    pub version: Option<String>,
    /// Store path, when realised.
    pub store_path: Option<String>,
    /// Planned action.
    pub action: String,
    /// Progress of that action.
    pub status: String,
    /// Free-form detail (e.g. build error excerpt).
    pub detail: Option<String>,
    /// Backend that performed the action (`nix`, `apt`, `flatpak`, …).
    ///
    /// `None` only for a row written before migration 5 learned the column; every new row has it.
    /// `nexa remove` uses it, with `package_id`, to decide whether Nexa owns a package.
    pub backend: Option<String>,
    /// What kind of source it came from (`nexa`, `nix`, `native`, `flatpak`, …).
    pub source: Option<String>,
    /// The name the backend used, when it differs from the package id.
    ///
    /// `package_id` is what the user typed; a manager's listing holds its own name
    /// (`nexa-live-test` versus `hello`). Comparing one against the other is how a successful
    /// install came to be reported as missing. `None` falls back to `package_id`, which is right
    /// for every backend that uses one name for both.
    pub identifier: Option<String>,
}

/// A registered repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryRecord {
    /// Repository id.
    pub id: String,
    /// Base URL.
    pub url: String,
    /// Kind (`official`, `community`, `local`).
    pub kind: String,
    /// Enabled channels.
    pub channels: Vec<String>,
    /// Trusted root key ids.
    pub trusted_keyids: Vec<String>,
    /// Whether the repository is enabled.
    pub enabled: bool,
    /// When it was added.
    pub added_at: DateTime<Utc>,
    /// Last successful sync.
    pub last_synced_at: Option<DateTime<Utc>>,
    /// Root key fingerprints the user pinned when registering it.
    pub root_fingerprints: Vec<String>,
    /// Whether the user allowed the first root to be adopted without a pin.
    pub trust_on_first_use: bool,
}

/// Trust state for one repository, as established by a successful `nexa sync`.
///
/// This is cached belief rather than authority: [`Self::trusted_root`] is a complete root
/// metadata document that was accepted once, and every later update is verified against it.
/// The stored versions are what make a rollback detectable across process restarts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryTrust {
    /// The accepted root metadata document, verbatim, or `None` before the first sync.
    pub trusted_root: Option<Vec<u8>>,
    /// JSON-encoded TUF versions last verified (`TrustedVersions`).
    pub versions: Option<String>,
    /// When `current` was last swapped in.
    pub metadata_fetched_at: Option<DateTime<Utc>>,
    /// SHA-256 fingerprints of root keys that have been trusted, most recent last.
    pub root_fingerprints: Vec<String>,
    /// Whether the first root may be accepted without a pre-shared fingerprint.
    pub trust_on_first_use: bool,
}
