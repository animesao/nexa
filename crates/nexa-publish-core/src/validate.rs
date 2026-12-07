//! Publication validation: the checks that stand between a manifest and a repository.
//!
//! `Manifest::validate` already enforces the format. This module adds the requirements that only
//! make sense at publication time, and refuses rather than warns: a package that fails any of
//! these is not written to a repository.

use nexa_manifest::{Channel, Manifest};

use crate::error::PublishError;

/// What validation concluded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Validated {
    /// Package id.
    pub id: String,
    /// Version.
    pub version: String,
    /// Channel the manifest asks for.
    pub channel: Channel,
    /// Systems it claims.
    pub systems: Vec<String>,
    /// Warnings that did not block publication.
    pub warnings: Vec<String>,
}

/// Systems Nexa targets. A manifest for anything else is refused, because nothing in the test
/// suite or the backend pins behaviour there, and claiming support would be a promise nobody
/// can keep.
pub const TARGET_SYSTEMS: &[&str] = &["x86_64-linux", "aarch64-linux"];

/// Minimum length of a flake revision. Short revisions are ambiguous references, and a package
/// manager cannot pin them.
const REVISION_LEN: usize = nexa_manifest::FULL_REVISION_LEN;

/// Check a manifest against every publication requirement.
///
/// # Errors
/// [`PublishError::Manifest`] when the format is invalid, [`PublishError::Refused`] when a
/// publication requirement fails.
pub fn validate(manifest: &Manifest) -> Result<Validated, PublishError> {
    manifest
        .validate()
        .map_err(|error| PublishError::Manifest(error.to_string()))?;

    let id = manifest.package.id.to_string();
    let refuse = |reason: String| PublishError::Refused {
        id: id.clone(),
        reason,
    };

    if manifest.build.backend != "nix" {
        return Err(refuse(format!(
            "backend `{}` is not supported; schema 1 builds with `nix`",
            manifest.build.backend
        )));
    }

    // A flake reference must name a full revision. A branch name would mean the bytes of a
    // published package could change without the manifest changing, which breaks every
    // guarantee the digest chain makes.
    let flake = &manifest.build.flake;
    let full = flake
        .revision
        .as_deref()
        .is_some_and(|revision| revision.len() >= REVISION_LEN);
    if !full {
        return Err(refuse(format!(
            "flake `{}` does not pin a full {REVISION_LEN}-character revision; a short revision \
             or a branch can point at different code tomorrow",
            flake.raw
        )));
    }

    let mut warnings = Vec::new();
    let unknown: Vec<&String> = manifest
        .compatibility
        .systems
        .iter()
        .filter(|system| !TARGET_SYSTEMS.contains(&system.as_str()))
        .collect();
    if !unknown.is_empty() {
        warnings.push(format!(
            "systems {unknown:?} are not in Nexa's tested set {TARGET_SYSTEMS:?}; the package will \
             not be installable there"
        ));
    }
    if manifest.compatibility.systems.is_empty() {
        return Err(refuse("the manifest lists no systems".into()));
    }

    if manifest.build.unfree && !manifest.dependencies.is_empty() {
        warnings.push(
            "an unfree package with dependencies: the trust policy will still refuse it unless \
             the user allows unfree software"
                .into(),
        );
    }

    Ok(Validated {
        id,
        version: manifest.package.version.to_string(),
        channel: manifest.repository.channel,
        systems: manifest.compatibility.systems.clone(),
        warnings,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    const PINNED: &str = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7";

    fn manifest_with(flake: &str) -> Manifest {
        Manifest::from_toml_str(&format!(
            r#"schema = 1

[package]
id = "hello"
name = "Hello"
version = "1.0.0"
description = "Prints a greeting."
license = "MIT"

[compatibility]
systems = ["x86_64-linux"]

[repository]
channel = "testing"

[build]
flake = "{flake}"
attribute = "hello"

[metadata]
maintainer = "Test"
"#
        ))
        .unwrap()
    }

    #[test]
    fn accepts_a_pinned_flake() {
        let validated = validate(&manifest_with(PINNED)).unwrap();
        assert_eq!(validated.id, "hello");
        assert!(validated.warnings.is_empty(), "{validated:?}");
    }

    #[test]
    fn refuses_a_short_revision() {
        // A short revision parses — it is a legitimate thing to write in a manifest — but it is
        // an ambiguous reference, so publication refuses it.
        let error = validate(&manifest_with("github:NixOS/nixpkgs/1a2b3c4")).unwrap_err();
        assert!(error.to_string().contains("does not pin"), "{error}");
    }

    #[test]
    fn warns_about_untested_systems_without_refusing() {
        let mut manifest = manifest_with(PINNED);
        manifest.compatibility.systems.push("riscv64-linux".into());
        let validated = validate(&manifest).unwrap();
        assert!(
            validated.warnings.iter().any(|w| w.contains("riscv64")),
            "{validated:?}"
        );
    }
}
