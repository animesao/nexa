//! Repository and channel index formats.
//!
//! Indexes are data, versioned, and validated on load. `deny_unknown_fields` keeps old
//! Nexa clients from silently ignoring fields that change meaning in newer formats.

use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use semver::Version;
use serde::{Deserialize, Serialize};

use nexa_manifest::Channel;

use crate::error::RepositoryError;

/// Highest repository format this build understands.
pub const FORMAT_VERSION: u32 = 1;

/// What kind of repository this is; drives the trust policy applied to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepositoryKind {
    /// Maintained by the distribution; reviewed packages.
    Official,
    /// Third-party packages, reviewed less strictly, opt-in.
    Community,
    /// Local directory used for development.
    Local,
}

impl RepositoryKind {
    /// Whether packages from this kind are trusted by default.
    #[must_use]
    pub fn is_default_trusted(self) -> bool {
        matches!(self, Self::Official | Self::Local)
    }
}

/// `repository.json` — the top-level descriptor of a repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositoryIndex {
    /// Format version.
    pub format: u32,
    /// Stable repository identifier.
    pub id: String,
    /// Human name.
    pub name: String,
    /// Kind.
    pub kind: RepositoryKind,
    /// Base URL or path from which artefacts are fetched.
    pub base_url: String,
    /// Channels this repository serves.
    pub channels: Vec<Channel>,
    /// TUF key ids trusted for this repository, if it is signed.
    #[serde(default)]
    pub trusted_keyids: Vec<String>,
    /// Generation timestamp of the descriptor.
    pub generated_at: DateTime<Utc>,
}

impl RepositoryIndex {
    /// Parse a `repository.json`.
    ///
    /// # Errors
    /// [`RepositoryError::UnsupportedFormat`] for newer formats,
    /// [`RepositoryError::InvalidIndex`] for structural problems.
    pub fn parse(text: &str) -> Result<Self, RepositoryError> {
        let index: Self =
            serde_json::from_str(text).map_err(|e| RepositoryError::InvalidIndex {
                path: PathBuf::from("repository.json"),
                detail: e.to_string(),
            })?;
        index.validate()?;
        Ok(index)
    }

    /// Read `repository.json` from a directory.
    ///
    /// # Errors
    /// I/O and parsing errors.
    pub fn load(dir: impl AsRef<std::path::Path>) -> Result<Self, RepositoryError> {
        let path = dir.as_ref().join("repository.json");
        let text = std::fs::read_to_string(&path).map_err(|source| RepositoryError::Io {
            path: path.clone(),
            source,
        })?;
        Self::parse(&text)
    }

    /// Validate invariants that JSON Schema cannot express.
    ///
    /// # Errors
    /// [`RepositoryError::UnsupportedFormat`] or [`RepositoryError::InvalidIndex`].
    pub fn validate(&self) -> Result<(), RepositoryError> {
        if self.format > FORMAT_VERSION {
            return Err(RepositoryError::UnsupportedFormat {
                id: self.id.clone(),
                found: self.format,
                supported: FORMAT_VERSION,
            });
        }
        if self.format == 0 {
            return Err(RepositoryError::InvalidIndex {
                path: PathBuf::from("repository.json"),
                detail: "format must be >= 1".into(),
            });
        }
        if self.id.is_empty()
            || !self
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(RepositoryError::InvalidIndex {
                path: PathBuf::from("repository.json"),
                detail: "id must be non-empty and contain only a-z, 0-9 and '-'".into(),
            });
        }
        if self.channels.is_empty() {
            return Err(RepositoryError::InvalidIndex {
                path: PathBuf::from("repository.json"),
                detail: "a repository must expose at least one channel".into(),
            });
        }
        let mut seen = std::collections::BTreeSet::new();
        for channel in &self.channels {
            if !seen.insert(channel.as_str()) {
                return Err(RepositoryError::InvalidIndex {
                    path: PathBuf::from("repository.json"),
                    detail: format!("channel `{channel}` listed twice"),
                });
            }
        }
        let base =
            self.base_url
                .parse::<url::Url>()
                .map_err(|e| RepositoryError::InvalidIndex {
                    path: PathBuf::from("repository.json"),
                    detail: format!("base_url is not a URL: {e}"),
                })?;
        if base.scheme() != "https" && !base.scheme().eq_ignore_ascii_case("file") {
            return Err(RepositoryError::InvalidIndex {
                path: PathBuf::from("repository.json"),
                detail: format!("base_url must use https (found `{}`)", base.scheme()),
            });
        }
        Ok(())
    }

    /// Whether this repository serves a channel.
    #[must_use]
    pub fn serves(&self, channel: Channel) -> bool {
        self.channels.contains(&channel)
    }
}

/// One package version inside a channel index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageEntry {
    /// Package id.
    pub id: String,
    /// Software version.
    pub version: Version,
    /// Systems this build supports.
    pub systems: Vec<String>,
    /// SHA-256 (`sha256:<hex>`) of the rendered `package.toml`.
    pub manifest_sha256: String,
    /// Repository-relative path to the manifest.
    pub manifest_path: String,
    /// Repository-relative path to the artefact (NAR). Absent when only a cache serves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artefact_path: Option<String>,
    /// SHA-256 of the artefact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artefact_sha256: Option<String>,
    /// Artefact size in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artefact_size: Option<u64>,
    /// Short description copied from the manifest so search needs no extra fetch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Extra key/values a client may use for filtering (e.g. `store_path`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, String>,
    /// Publication time, for "newest first" listings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<DateTime<Utc>>,
}

/// `<channel>/index.json` — the package list for one channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelIndex {
    /// Format version.
    pub format: u32,
    /// Repository this index belongs to.
    pub repository: String,
    /// Channel.
    pub channel: Channel,
    /// Index generation time.
    pub generated_at: DateTime<Utc>,
    /// Entries, one per package version.
    pub packages: Vec<PackageEntry>,
    /// Ed25519 signature over the canonical JSON of this document (without this field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<nexa_security::signing::SignedBy>,
}

impl ChannelIndex {
    /// Parse and validate a channel index.
    ///
    /// # Errors
    /// [`RepositoryError::InvalidIndex`] for any structural or semantic problem.
    pub fn parse(text: &str) -> Result<Self, RepositoryError> {
        let index: Self =
            serde_json::from_str(text).map_err(|e| RepositoryError::InvalidIndex {
                path: PathBuf::from("index.json"),
                detail: e.to_string(),
            })?;
        index.validate()?;
        Ok(index)
    }

    /// Read `<dir>/<channel>/index.json`.
    ///
    /// # Errors
    /// I/O and parsing errors.
    pub fn load(
        dir: impl AsRef<std::path::Path>,
        channel: Channel,
    ) -> Result<Self, RepositoryError> {
        let path = dir.as_ref().join(channel.as_str()).join("index.json");
        let text = std::fs::read_to_string(&path).map_err(|source| RepositoryError::Io {
            path: path.clone(),
            source,
        })?;
        Self::parse(&text)
    }

    /// Validate the index.
    ///
    /// # Errors
    /// [`RepositoryError::InvalidIndex`].
    pub fn validate(&self) -> Result<(), RepositoryError> {
        let fail = |detail: String| RepositoryError::InvalidIndex {
            path: PathBuf::from("index.json"),
            detail,
        };
        if self.format > FORMAT_VERSION {
            return Err(RepositoryError::UnsupportedFormat {
                id: self.repository.clone(),
                found: self.format,
                supported: FORMAT_VERSION,
            });
        }
        if self.repository.is_empty() {
            return Err(fail("repository id is empty".into()));
        }
        let mut seen = std::collections::BTreeSet::new();
        for entry in &self.packages {
            if entry.id.is_empty() {
                return Err(fail("package entry has an empty id".into()));
            }
            if entry.systems.is_empty() {
                return Err(fail(format!("`{}` lists no systems", entry.id)));
            }
            if nexa_security::hash::Digest::parse(&entry.manifest_sha256).is_err() {
                return Err(fail(format!(
                    "`{}` has a malformed manifest digest",
                    entry.id
                )));
            }
            if entry.manifest_path.contains("..") || entry.manifest_path.starts_with('/') {
                return Err(fail(format!("`{}` has an unsafe manifest path", entry.id)));
            }
            if let Some(artefact) = &entry.artefact_path
                && (artefact.contains("..") || artefact.starts_with('/'))
            {
                return Err(fail(format!("`{}` has an unsafe artefact path", entry.id)));
            }
            if !seen.insert((entry.id.clone(), entry.version.clone())) {
                return Err(fail(format!(
                    "`{}` {} listed twice",
                    entry.id, entry.version
                )));
            }
        }
        Ok(())
    }

    /// All entries for one package id, newest version first.
    #[must_use]
    pub fn versions(&self, id: &str) -> Vec<&PackageEntry> {
        let mut matches: Vec<&PackageEntry> = self.packages.iter().filter(|e| e.id == id).collect();
        matches.sort_by(|a, b| b.version.cmp(&a.version));
        matches
    }

    /// The best entry for `id` on `system`: newest version that supports it.
    #[must_use]
    pub fn resolve(&self, id: &str, system: &str) -> Option<&PackageEntry> {
        self.versions(id)
            .into_iter()
            .find(|e| e.systems.iter().any(|s| s == system))
    }
}

/// Case-insensitive search across id, name and summary.
#[must_use]
pub fn matches_query(entry: &PackageEntry, query: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let needle = query.to_ascii_lowercase();
    entry.id.to_ascii_lowercase().contains(&needle)
        || entry
            .summary
            .as_ref()
            .is_some_and(|summary| summary.to_ascii_lowercase().contains(&needle))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    const REPOSITORY: &str = r#"{
      "format": 1,
      "id": "nexa-official",
      "name": "Nexa Official",
      "kind": "official",
      "base_url": "https://packages.nexa.example/",
      "channels": ["stable", "testing"],
      "trusted_keyids": ["stable-root"],
      "generated_at": "2026-12-01T00:00:00Z"
    }"#;

    #[test]
    fn parses_repository_descriptor() {
        let index = RepositoryIndex::parse(REPOSITORY).unwrap();
        assert_eq!(index.id, "nexa-official");
        assert!(index.serves(Channel::Stable));
        assert!(!index.serves(Channel::Edge));
        assert!(index.kind.is_default_trusted());
    }

    #[test]
    fn rejects_http_base_url_and_newer_formats() {
        let http = REPOSITORY.replace("https://", "http://");
        assert!(RepositoryIndex::parse(&http).is_err());

        let newer = REPOSITORY.replace("\"format\": 1", "\"format\": 9");
        assert!(matches!(
            RepositoryIndex::parse(&newer),
            Err(RepositoryError::UnsupportedFormat { found: 9, .. })
        ));
    }

    #[test]
    fn rejects_duplicate_channels_and_bad_ids() {
        let dup = REPOSITORY.replace(r#"["stable", "testing"]"#, r#"["stable", "stable"]"#);
        assert!(RepositoryIndex::parse(&dup).is_err());
        let bad_id = REPOSITORY.replace("nexa-official", "nexa official");
        assert!(RepositoryIndex::parse(&bad_id).is_err());
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let extra = REPOSITORY.replace("\"format\": 1,", "\"format\": 1, \"surprise\": true,");
        assert!(RepositoryIndex::parse(&extra).is_err());
    }

    fn entry(id: &str, version: &str, systems: &[&str]) -> PackageEntry {
        PackageEntry {
            id: id.to_string(),
            version: Version::parse(version).unwrap(),
            systems: systems.iter().map(ToString::to_string).collect(),
            manifest_sha256: nexa_security::hash::Digest::sha256(id.as_bytes()).to_string(),
            manifest_path: format!("stable/{id}/{version}/package.toml"),
            artefact_path: None,
            artefact_sha256: None,
            artefact_size: None,
            summary: Some(format!("{id} summary")),
            extra: BTreeMap::new(),
            published_at: None,
        }
    }

    fn channel(entries: Vec<PackageEntry>) -> ChannelIndex {
        ChannelIndex {
            format: 1,
            repository: "nexa-official".into(),
            channel: Channel::Stable,
            generated_at: Utc::now(),
            packages: entries,
            signature: None,
        }
    }

    #[test]
    fn resolves_newest_compatible_version() {
        let index = channel(vec![
            entry("firefox", "127.0.0", &["x86_64-linux"]),
            entry("firefox", "128.0.0", &["x86_64-linux"]),
            entry("firefox", "129.0.0", &["aarch64-linux"]),
        ]);
        assert_eq!(
            index
                .resolve("firefox", "x86_64-linux")
                .unwrap()
                .version
                .to_string(),
            "128.0.0"
        );
        assert_eq!(
            index
                .resolve("firefox", "aarch64-linux")
                .unwrap()
                .version
                .to_string(),
            "129.0.0"
        );
        assert!(index.resolve("firefox", "riscv64-linux").is_none());
    }

    #[test]
    fn rejects_invalid_entries() {
        let mut bad = entry("firefox", "128.0.0", &[]);
        bad.id = "firefox".into();
        assert!(channel(vec![bad]).validate().is_err());

        let mut traversal = entry("firefox", "1.0.0", &["x86_64-linux"]);
        traversal.manifest_path = "../../etc/passwd".into();
        assert!(channel(vec![traversal]).validate().is_err());

        let duplicate = channel(vec![
            entry("firefox", "1.0.0", &["x86_64-linux"]),
            entry("firefox", "1.0.0", &["x86_64-linux"]),
        ]);
        assert!(duplicate.validate().is_err());
    }

    #[test]
    fn search_is_case_insensitive() {
        let e = entry("Firefox", "1.0.0", &["x86_64-linux"]);
        assert!(matches_query(&e, "FIRE"));
        assert!(matches_query(&e, "summary"));
        assert!(matches_query(&e, ""));
        assert!(!matches_query(&e, "chromium"));
    }
}
