//! Backend-neutral domain model.
//!
//! These types are the vocabulary of the transaction engine. They deliberately avoid
//! Nix terminology (no "derivation path" leaks upward; we say [`BuildOutput`]).

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::BackendError;

/// A validated path inside a content-addressed store.
///
/// Invariants enforced by [`StorePath::parse`]: absolute path, parent directory is a store
/// directory, exactly one path component below it, and the component is
/// `<32 hex chars>-<name>` with a non-empty name. This is the *documented* Nix store path
/// layout; Nexa never walks store internals beyond what these invariants allow.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct StorePath(String);

/// Nix uses a base32 alphabet that omits `e`, `o`, `u` and `t` to avoid ambiguity.
fn is_nix_base32(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'a'..=b'd' | b'f'..=b'n' | b'p'..=b's' | b'v'..=b'z')
}

impl StorePath {
    /// Parse and validate a store path.
    ///
    /// Returns [`BackendError::Parse`] for anything that is not a well-formed store path.
    pub fn parse(raw: impl Into<String>) -> Result<Self, BackendError> {
        let raw = raw.into();
        if !raw.starts_with('/') {
            return Err(BackendError::Parse {
                subject: "store path".into(),
                detail: format!("`{raw}` is not absolute"),
            });
        }
        let path = Path::new(&raw);
        if path.components().count() < 4 {
            return Err(BackendError::Parse {
                subject: "store path".into(),
                detail: format!("`{raw}` is too shallow to be a store path"),
            });
        }
        let base =
            path.file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| BackendError::Parse {
                    subject: "store path".into(),
                    detail: format!("`{raw}` has no file name"),
                })?;
        let (hash, name) = base.split_once('-').ok_or_else(|| BackendError::Parse {
            subject: "store path".into(),
            detail: format!("`{base}` is missing the `<hash>-<name>` prefix"),
        })?;
        let hash_ok = hash.len() == 32 && hash.bytes().all(is_nix_base32);
        if !hash_ok {
            return Err(BackendError::Parse {
                subject: "store path".into(),
                detail: format!("`{hash}` is not a 32-character store hash"),
            });
        }
        if name.is_empty() || name.len() > 211 {
            return Err(BackendError::Parse {
                subject: "store path".into(),
                detail: "store path name must be 1..=211 characters".into(),
            });
        }
        Ok(Self(raw))
    }

    /// The full store path as a string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The human-meaningful name component, e.g. `firefox-128.0` in
    /// `/nix/store/<hash>-firefox-128.0`.
    #[must_use]
    pub fn name(&self) -> &str {
        let base = self.0.rsplit('/').next().unwrap_or_default();
        base.split_once('-').map_or(base, |(_, name)| name)
    }
}

impl fmt::Display for StorePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<StorePath> for String {
    fn from(value: StorePath) -> Self {
        value.0
    }
}

impl TryFrom<String> for StorePath {
    type Error = BackendError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl FromStr for StorePath {
    type Err = BackendError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Identifies one profile managed by a backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileRef {
    /// Absolute path of the profile symlink or directory.
    pub path: PathBuf,
    /// Whether this is the system profile (privileged) or a user profile.
    pub scope: Scope,
}

/// Separation of user and system operations, enforced throughout Nexa.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// A profile owned by the invoking user; never requires root.
    User,
    /// The NixOS system profile; every operation is planned and confirmed.
    System,
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::User => "user",
            Self::System => "system",
        })
    }
}

impl ProfileRef {
    /// Convenience constructor.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>, scope: Scope) -> Self {
        Self {
            path: path.into(),
            scope,
        }
    }
}

/// A package as the backend knows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageInfo {
    /// Attribute or package name under which it was requested.
    pub attribute: String,
    /// Package name as reported by the backend, if known.
    pub name: Option<String>,
    /// Version as reported by the backend, if known.
    pub version: Option<String>,
    /// One-line description, if the backend exposes one.
    pub description: Option<String>,
    /// System (platform) the package was evaluated for.
    pub system: String,
    /// Store path, present only after realisation.
    pub store_path: Option<StorePath>,
}

/// A candidate attribute discovered for a package id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttributeCandidate {
    /// Flake reference or nixpkgs channel the attribute lives in.
    pub flake: String,
    /// Attribute path within the flake, e.g. `firefox` or `python3Packages.requests`.
    pub attribute: String,
    /// Version reported by evaluation, when available.
    pub version: Option<String>,
    /// Exactly which inputs were pinned, as recorded in the manifest.
    pub pinned_inputs: BTreeSet<String>,
}

/// Query for [`crate::PackageBackend::find_attributes`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeQuery {
    /// Flake reference, e.g. `nixpkgs` resolved from a manifest's pinned input.
    pub flake: String,
    /// Attribute path to probe.
    pub attribute: String,
    /// Target system, e.g. `x86_64-linux`.
    pub system: String,
    /// Hard time budget for evaluation.
    pub timeout: std::time::Duration,
}

/// How a package is built: a fully pinned Nix description.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivationSpec {
    /// Flake reference, e.g. `github:NixOS/nixpkgs/<rev>`.
    pub flake: String,
    /// Attribute path within the flake.
    pub attribute: String,
    /// Locked flake inputs (`nix flake metadata --json`) at publish time.
    pub locked_inputs: std::collections::BTreeMap<String, String>,
    /// Store path the derivation evaluates to, if pre-computed at publish time.
    pub drv_path: Option<String>,
}

/// Request to build one derivation without installing it.
///
/// Serializable so a caller that owns a plan outside the process (the publishing CLI writing a
/// build record, the future GUI queueing work) does not have to mirror this type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildRequest {
    /// What to build.
    pub spec: DerivationSpec,
    /// Whether substitutes from the configured binary caches may be used.
    pub allow_substitution: bool,
    /// Optional wall-clock budget for the whole build.
    pub timeout: Option<std::time::Duration>,
}

/// Result of a successful build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildOutput {
    /// Derivation path, when the backend reports one. This is the identity of what was built,
    /// which the publishing pipeline records next to the outputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derivation: Option<String>,
    /// Realised store paths, primary output first.
    pub outputs: Vec<StorePath>,
    /// Whether the result came from a binary cache (no local compilation).
    pub substituted: bool,
    /// Attestation report produced by the backend when it supports one.
    pub attestation: Option<String>,
}

impl BuildOutput {
    /// The primary ("out") store path.
    ///
    /// # Errors
    /// Returns [`BackendError::Inconsistent`] if the build reported no outputs.
    pub fn primary(&self) -> Result<&StorePath, BackendError> {
        self.outputs.first().ok_or_else(|| {
            BackendError::Inconsistent("build completed without producing any output".into())
        })
    }
}

/// Request to add store paths to a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallRequest {
    /// Target profile.
    pub profile: ProfileRef,
    /// Store paths to add.
    pub packages: Vec<StorePath>,
    /// Existing generations to keep after the new one is created.
    pub keep_generations: Option<u32>,
    /// Never switch the profile until every path is realised and verified.
    pub atomic: bool,
}

/// Request to remove store paths from a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveRequest {
    /// Target profile.
    pub profile: ProfileRef,
    /// Store paths to remove.
    pub packages: Vec<StorePath>,
    /// Existing generations to keep after the new one is created.
    pub keep_generations: Option<u32>,
}

/// One installed package in a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPackage {
    /// Install name (may be a symlink name in the profile).
    pub name: String,
    /// Store path backing it.
    pub store_path: Option<StorePath>,
}

/// A profile generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Generation {
    /// Generation number as assigned by the backend (monotonic, 1-based).
    pub number: u64,
    /// When the generation was created, if the backend records it.
    pub created: Option<DateTime<Utc>>,
    /// Store path of the profile generation.
    pub path: Option<StorePath>,
    /// Whether this is the currently active generation.
    pub current: bool,
}

/// Request to roll a profile back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollbackRequest {
    /// Profile to roll back.
    pub profile: ProfileRef,
    /// Target generation; `None` means "the previous generation".
    pub to_generation: Option<u64>,
}

/// Result of a profile mutation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedChange {
    /// Generation that became active.
    pub generation: u64,
    /// Number of packages added.
    pub added: usize,
    /// Number of packages removed.
    pub removed: usize,
    /// Store paths that were left untouched.
    pub unchanged: usize,
}

/// Report from verifying store integrity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreVerification {
    /// Paths that verified successfully.
    pub ok: Vec<StorePath>,
    /// Paths whose content does not match their hash, or that are otherwise invalid.
    pub corrupt: Vec<StorePath>,
    /// Paths referenced by the profile but missing from the store.
    pub missing: Vec<StorePath>,
}

impl StoreVerification {
    /// True when nothing is corrupt or missing.
    #[must_use]
    pub fn is_healthy(&self) -> bool {
        self.corrupt.is_empty() && self.missing.is_empty()
    }
}

/// Report produced by a backend after realising a build plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealisationReport {
    /// Primary output store path.
    pub store_path: StorePath,
    /// Size on disk in bytes, when reported.
    pub size_bytes: Option<u64>,
    /// Whether it was fetched from a cache.
    pub substituted: bool,
}

/// Identifies the backend and its version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendIdentity {
    /// Short backend name, e.g. `nix`.
    pub name: &'static str,
    /// Version string reported by the backend.
    pub version: String,
    /// Whether the backend daemon/store is reachable.
    pub reachable: bool,
    /// Store directory in use.
    pub store_dir: Option<PathBuf>,
}

/// Structured progress, emitted by backends and forwarded to the UI layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProgressEvent {
    /// A stage started.
    Stage {
        /// Stable machine key, e.g. `download`, `build`, `verify`.
        key: &'static str,
        /// Human sentence.
        message: String,
    },
    /// A unit of work progressed.
    Progress {
        /// Stage key.
        key: &'static str,
        /// Completed units, when known.
        done: Option<u64>,
        /// Total units, when known.
        total: Option<u64>,
    },
    /// A stage finished.
    StageDone {
        /// Stage key.
        key: &'static str,
    },
    /// Backend diagnostic line, kept at debug level by default.
    Diagnostic(String),
}

/// Receives [`ProgressEvent`]s. Implementations must be cheap and must not block.
pub trait ProgressSink: Send + Sync {
    /// Report an event.
    fn emit(&self, event: ProgressEvent);
}

impl ProgressSink for () {
    fn emit(&self, _event: ProgressEvent) {}
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::*;

    const GOOD: &str = "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-firefox-128.0";

    #[test]
    fn accepts_well_formed_store_path() {
        let p = StorePath::parse(GOOD).unwrap();
        assert_eq!(p.name(), "firefox-128.0");
        assert_eq!(p.as_str(), GOOD);
    }

    #[test]
    fn rejects_relative_and_shallow_paths() {
        assert!(StorePath::parse("nix/store/x-firefox").is_err());
        assert!(StorePath::parse("/firefox").is_err());
    }

    #[test]
    fn rejects_bad_hash_component() {
        assert!(StorePath::parse("/nix/store/short-firefox").is_err());
        assert!(StorePath::parse("/nix/store/0123456789abcdef0123456789abcdeZ-firefox-1").is_err());
        assert!(StorePath::parse("/nix/store/0123456789abcdef0123456789abcdef-firefox-1").is_err());
    }

    #[test]
    fn rejects_missing_name() {
        assert!(StorePath::parse("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-").is_err());
    }

    #[test]
    fn rejects_traversal_component() {
        assert!(StorePath::parse("/nix/store/../etc/passwd").is_err());
    }

    #[test]
    fn round_trips_through_serde() {
        let p = StorePath::parse(GOOD).unwrap();
        let json = serde_json::to_string(&p).unwrap();
        let back: StorePath = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
    }
}
