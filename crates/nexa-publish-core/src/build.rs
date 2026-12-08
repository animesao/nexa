//! The record of a real build, and the check that binds it to a manifest.
//!
//! `nexa publish build` runs the backend and writes this file next to the manifest. Publication
//! then refuses to proceed unless the record was produced from the *exact bytes* being published:
//! a build of a different `package.toml` is a different package, and signing it would attach a
//! digest to a manifest nobody built.
//!
//! The file is not part of the repository contract (`publication.json` is what clients may ignore
//! and mirrors copy); it is the local hand-off between `build` and `publish`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use nexa_manifest::{Channel, Manifest};
use nexa_security::hash::Digest;

use crate::error::{PublishError, io};
use crate::record::PublishedOutput;

/// Format of [`BuildRecord`]. A newer one is refused rather than partially understood.
pub const BUILD_RECORD_FORMAT: u32 = 1;

/// Conventional file name, written next to the manifest.
pub const BUILD_RECORD_FILE: &str = "nexa-build.json";

/// What a build produced, as the backend reported it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildRecord {
    /// Format version.
    pub format: u32,
    /// Package id, as declared.
    pub package: String,
    /// Version, as declared.
    pub version: String,
    /// Channel the manifest asked for.
    pub channel: Channel,
    /// Systems the build claims.
    pub systems: Vec<String>,
    /// Digest of the exact manifest bytes that were built. This is the binding.
    pub manifest_sha256: String,
    /// Backend that produced the outputs (`nix`).
    pub backend: String,
    /// Derivation path, when Nix reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derivation: Option<String>,
    /// Store outputs, primary first.
    pub outputs: Vec<PublishedOutput>,
    /// Whether the outputs came from a binary cache instead of being built locally.
    #[serde(default)]
    pub substituted: bool,
    /// Locked flake inputs captured at build time, for auditing.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub locked_inputs: BTreeMap<String, String>,
    /// When the build finished.
    pub built_at: DateTime<Utc>,
}

impl BuildRecord {
    /// Start a record for `manifest`, seeded from the manifest and dated now.
    ///
    /// Everything the manifest itself determines (id, version, channel, systems, the digest of
    /// `manifest_text`) is filled in here, so the binding between the record and the published
    /// bytes cannot be forgotten or hand-typed. `outputs` deliberately stays empty: the caller
    /// records what the backend actually produced, and [`BuildRecord::load`] refuses a record
    /// with no outputs, so a half-filled record cannot be mistaken for a build.
    #[must_use]
    pub fn for_manifest(manifest: &Manifest, manifest_text: &str) -> Self {
        Self {
            format: BUILD_RECORD_FORMAT,
            package: manifest.package.id.to_string(),
            version: manifest.package.version.to_string(),
            channel: manifest.repository.channel,
            systems: manifest.compatibility.systems.clone(),
            manifest_sha256: Digest::sha256(manifest_text.as_bytes()).to_string(),
            backend: manifest.build.backend.clone(),
            derivation: None,
            outputs: Vec::new(),
            substituted: false,
            locked_inputs: BTreeMap::new(),
            built_at: Utc::now(),
        }
    }

    /// Where the record lives for a manifest: beside it, so `nexa publish build` and
    /// `nexa publish publish` agree without a flag.
    #[must_use]
    pub fn path_for(manifest: &Path) -> PathBuf {
        manifest
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(BUILD_RECORD_FILE)
    }

    /// Load a record.
    ///
    /// # Errors
    /// [`PublishError::Missing`] when the file does not exist, or a decode error.
    pub fn load(path: &Path) -> Result<Self, PublishError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(PublishError::Missing {
                    path: path.to_path_buf(),
                    what: "a build record (`nexa publish build` writes it)".into(),
                });
            }
            Err(error) => return Err(io(path)(error)),
        };
        let record: Self = serde_json::from_str(&text).map_err(|error| PublishError::Encode {
            what: "nexa-build.json",
            detail: format!("{}: {error}", path.display()),
        })?;
        record.check(path)?;
        Ok(record)
    }

    /// Write the record.
    ///
    /// # Errors
    /// I/O or serialisation failure.
    pub fn save(&self, path: &Path) -> Result<(), PublishError> {
        let body = serde_json::to_vec_pretty(self).map_err(|error| PublishError::Encode {
            what: "nexa-build.json",
            detail: error.to_string(),
        })?;
        std::fs::write(path, body).map_err(io(path))
    }

    fn check(&self, path: &Path) -> Result<(), PublishError> {
        if self.format > BUILD_RECORD_FORMAT {
            return Err(PublishError::Encode {
                what: "nexa-build.json",
                detail: format!(
                    "{}: format {} is newer than this Nexa understands ({BUILD_RECORD_FORMAT}); \
                     rebuild with this version",
                    path.display(),
                    self.format
                ),
            });
        }
        if self.outputs.is_empty() {
            return Err(PublishError::Encode {
                what: "nexa-build.json",
                detail: format!("{}: the record lists no build outputs", path.display()),
            });
        }
        for output in &self.outputs {
            if !output.store_path.starts_with('/') {
                return Err(PublishError::Encode {
                    what: "nexa-build.json",
                    detail: format!(
                        "{}: `{}` is not an absolute store path",
                        path.display(),
                        output.store_path
                    ),
                });
            }
        }
        Ok(())
    }

    /// Whether this record was produced from exactly `manifest_text`.
    #[must_use]
    pub fn was_built_from(&self, manifest_text: &str) -> bool {
        self.manifest_sha256 == Digest::sha256(manifest_text.as_bytes()).to_string()
    }

    /// The record's outputs, for the publication record.
    #[must_use]
    pub fn outputs(&self) -> Vec<PublishedOutput> {
        self.outputs.clone()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    const MANIFEST: &str = r#"schema = 1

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
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "hello"

[metadata]
maintainer = "Test Maintainer"
"#;

    fn record() -> BuildRecord {
        let manifest = Manifest::from_toml_str(MANIFEST).expect("valid manifest");
        let mut record = BuildRecord::for_manifest(&manifest, MANIFEST);
        record.channel = Channel::Testing;
        record.outputs = vec![PublishedOutput {
            store_path: "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-hello-1.0.0".into(),
            nar_sha256: None,
            size: Some(12),
        }];
        record
    }

    #[test]
    fn is_bound_to_the_manifest_bytes_it_built() {
        let record = record();
        assert!(record.was_built_from(MANIFEST));
        assert!(!record.was_built_from(&format!("{MANIFEST}\n")));
    }

    #[test]
    fn round_trips_through_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BUILD_RECORD_FILE);
        let record = record();
        record.save(&path).unwrap();
        assert_eq!(BuildRecord::load(&path).unwrap(), record);
    }

    #[test]
    fn a_record_with_no_outputs_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BUILD_RECORD_FILE);
        let mut record = record();
        record.outputs.clear();
        record.save(&path).unwrap();
        assert!(BuildRecord::load(&path).is_err());
    }

    #[test]
    fn a_newer_format_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BUILD_RECORD_FILE);
        let mut record = record();
        record.format = BUILD_RECORD_FORMAT + 1;
        record.save(&path).unwrap();
        let error = BuildRecord::load(&path).unwrap_err();
        assert!(error.to_string().contains("newer"), "{error}");
    }

    #[test]
    fn a_missing_record_says_how_to_make_one() {
        let dir = tempfile::tempdir().unwrap();
        let error = BuildRecord::load(&dir.path().join(BUILD_RECORD_FILE)).unwrap_err();
        assert!(error.to_string().contains("nexa publish build"), "{error}");
    }
}
