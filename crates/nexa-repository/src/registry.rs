//! Local registry: a directory tree that behaves like a repository.
//!
//! The registry is the offline, deterministic half of the repository layer. It is used by
//! tests, by `nexa-build publish --local`, and as the on-disk form of a downloaded
//! repository snapshot. Manifests are loaded lazily and verified against the index digest
//! every time they are read, so an edited manifest cannot masquerade as a reviewed one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use semver::Version;

use nexa_manifest::{Channel, Manifest};
use nexa_security::hash::Digest;

use crate::error::RepositoryError;
use crate::index::{ChannelIndex, PackageEntry, RepositoryIndex, matches_query};

/// A repository rooted at a directory.
#[derive(Debug, Clone)]
pub struct LocalRegistry {
    root: PathBuf,
    descriptor: RepositoryIndex,
    channels: BTreeMap<Channel, ChannelIndex>,
}

impl LocalRegistry {
    /// Open a registry directory and load every channel index it declares.
    ///
    /// # Errors
    /// [`RepositoryError::Io`] when the descriptor or a declared channel index is missing,
    /// plus all index validation errors.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, RepositoryError> {
        let root = root.as_ref().to_path_buf();
        let descriptor = RepositoryIndex::load(&root)?;
        let mut channels = BTreeMap::new();
        for channel in &descriptor.channels {
            let channel = *channel;
            let index = ChannelIndex::load(&root, channel)?;
            if index.repository != descriptor.id {
                return Err(RepositoryError::Inconsistent {
                    id: descriptor.id.clone(),
                    detail: format!(
                        "channel {channel} index declares repository `{}`",
                        index.repository
                    ),
                });
            }
            channels.insert(channel, index);
        }
        Ok(Self {
            root,
            descriptor,
            channels,
        })
    }

    /// The repository descriptor.
    #[must_use]
    pub fn descriptor(&self) -> &RepositoryIndex {
        &self.descriptor
    }

    /// Root directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Channels available locally.
    #[must_use]
    pub fn channels(&self) -> Vec<Channel> {
        self.channels.keys().copied().collect()
    }

    /// The index for a channel.
    #[must_use]
    pub fn channel_index(&self, channel: Channel) -> Option<&ChannelIndex> {
        self.channels.get(&channel)
    }

    /// Search one channel (or all channels when `channel` is `None`).
    ///
    /// Results are deduplicated by `(id, version)` across channels, with stable being
    /// preferred over testing, and testing over edge.
    #[must_use]
    pub fn search(&self, query: &str, channel: Option<Channel>) -> Vec<(Channel, &PackageEntry)> {
        let mut out: Vec<(Channel, &PackageEntry)> = Vec::new();
        let mut seen: BTreeMap<(String, Version), usize> = BTreeMap::new();
        for (current, index) in &self.channels {
            if channel.is_some_and(|wanted| wanted != *current) {
                continue;
            }
            for entry in &index.packages {
                if !matches_query(entry, query) {
                    continue;
                }
                let key = (entry.id.clone(), entry.version.clone());
                match seen.get(&key) {
                    Some(existing) => {
                        // Lower channel rank wins (stable = 0).
                        let existing_channel = out.get(*existing).map(|(c, _)| *c);
                        if existing_channel.is_some_and(|c| rank(c) > rank(*current)) {
                            if let Some(slot) = out.get_mut(*existing) {
                                *slot = (*current, entry);
                            }
                        }
                    }
                    None => {
                        seen.insert(key, out.len());
                        out.push((*current, entry));
                    }
                }
            }
        }
        out.sort_by(|a, b| {
            a.1.id
                .cmp(&b.1.id)
                .then_with(|| b.1.version.cmp(&a.1.version))
                .then_with(|| rank(a.0).cmp(&rank(b.0)))
        });
        out
    }

    /// The best entry for `id` on `system`, preferring `channel` and falling back to the
    /// other channels in trust order when `allow_fallback` is set.
    ///
    /// # Errors
    /// [`RepositoryError::PackageNotFound`] or [`RepositoryError::NotAvailable`].
    pub fn resolve(
        &self,
        id: &str,
        channel: Channel,
        system: &str,
        allow_fallback: bool,
    ) -> Result<(Channel, &PackageEntry), RepositoryError> {
        let order: Vec<Channel> = if allow_fallback {
            let mut channels = vec![channel];
            for candidate in Channel::ALL {
                if *candidate != channel && self.channels.contains_key(candidate) {
                    channels.push(*candidate);
                }
            }
            channels
        } else {
            vec![channel]
        };

        let mut found_package = false;
        for candidate in order {
            let Some(index) = self.channels.get(&candidate) else {
                continue;
            };
            if !index.packages.iter().any(|e| e.id == id) {
                continue;
            }
            found_package = true;
            if let Some(entry) = index.resolve(id, system) {
                return Ok((candidate, entry));
            }
        }
        if found_package {
            Err(RepositoryError::NotAvailable {
                id: id.to_string(),
                channel: channel.to_string(),
                system: system.to_string(),
            })
        } else {
            Err(RepositoryError::PackageNotFound(id.to_string()))
        }
    }

    /// Load and verify a manifest for an index entry.
    ///
    /// # Errors
    /// [`RepositoryError::ManifestMismatch`] if the bytes do not match the index digest,
    /// [`RepositoryError::Manifest`] if the manifest is invalid.
    pub fn manifest(&self, entry: &PackageEntry) -> Result<Manifest, RepositoryError> {
        let path = self.root.join(&entry.manifest_path);
        // Defence in depth: the index validator already rejects traversal, but the joined
        // path must also stay inside the registry root.
        let canonical_root = self
            .root
            .canonicalize()
            .map_err(|source| RepositoryError::Io {
                path: self.root.clone(),
                source,
            })?;
        let canonical = path.canonicalize().map_err(|source| RepositoryError::Io {
            path: path.clone(),
            source,
        })?;
        if !canonical.starts_with(&canonical_root) {
            return Err(RepositoryError::ManifestMismatch {
                id: entry.id.clone(),
            });
        }

        let bytes = std::fs::read(&canonical).map_err(|source| RepositoryError::Io {
            path: canonical.clone(),
            source,
        })?;
        let expected = Digest::parse(&entry.manifest_sha256)?;
        expected.verify(&Digest::sha256(&bytes)).map_err(|_| {
            RepositoryError::ManifestMismatch {
                id: entry.id.clone(),
            }
        })?;

        let text = String::from_utf8(bytes).map_err(|_| RepositoryError::InvalidIndex {
            path: canonical.clone(),
            detail: "manifest is not valid UTF-8".into(),
        })?;
        let manifest =
            Manifest::from_toml_str(&text).map_err(|source| RepositoryError::Manifest {
                id: entry.id.clone(),
                source,
            })?;
        manifest
            .validate()
            .map_err(|source| RepositoryError::Manifest {
                id: entry.id.clone(),
                source,
            })?;
        Ok(manifest)
    }

    /// All entries for one package id across channels.
    #[must_use]
    pub fn versions(&self, id: &str) -> Vec<(Channel, &PackageEntry)> {
        let mut out = Vec::new();
        for (channel, index) in &self.channels {
            for entry in index.versions(id) {
                out.push((*channel, entry));
            }
        }
        out.sort_by(|a, b| b.1.version.cmp(&a.1.version));
        out
    }
}

const fn rank(channel: Channel) -> u8 {
    match channel {
        Channel::Stable => 0,
        Channel::Testing => 1,
        Channel::Edge => 2,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::testing::FixtureRepo;

    #[test]
    fn opens_fixture_and_searches() {
        let repo = FixtureRepo::new();
        let registry = LocalRegistry::open(repo.path()).unwrap();
        assert_eq!(registry.channels(), vec![Channel::Stable, Channel::Testing]);

        let results = registry.search("fire", None);
        assert!(!results.is_empty());
        assert!(results.iter().all(|(_, e)| e.id.starts_with("fire")));
    }

    #[test]
    fn resolves_newest_for_system() {
        let repo = FixtureRepo::new();
        let registry = LocalRegistry::open(repo.path()).unwrap();
        let (channel, entry) = registry
            .resolve("firefox", Channel::Stable, "x86_64-linux", false)
            .unwrap();
        assert_eq!(channel, Channel::Stable);
        assert_eq!(entry.version.to_string(), "128.0.0");
    }

    #[test]
    fn reports_missing_and_incompatible() {
        let repo = FixtureRepo::new();
        let registry = LocalRegistry::open(repo.path()).unwrap();
        assert!(matches!(
            registry.resolve("nope", Channel::Stable, "x86_64-linux", false),
            Err(RepositoryError::PackageNotFound(_))
        ));
        assert!(matches!(
            registry.resolve("firefox", Channel::Stable, "riscv64-linux", false),
            Err(RepositoryError::NotAvailable { .. })
        ));
    }

    #[test]
    fn loads_and_validates_manifest() {
        let repo = FixtureRepo::new();
        let registry = LocalRegistry::open(repo.path()).unwrap();
        let (_, entry) = registry
            .resolve("firefox", Channel::Stable, "x86_64-linux", false)
            .unwrap();
        let manifest = registry.manifest(entry).unwrap();
        assert_eq!(manifest.package.id.as_str(), "firefox");
    }

    #[test]
    fn detects_tampered_manifest() {
        let repo = FixtureRepo::new();
        let registry = LocalRegistry::open(repo.path()).unwrap();
        let (_, entry) = registry
            .resolve("firefox", Channel::Stable, "x86_64-linux", false)
            .unwrap();
        let path = repo.path().join(&entry.manifest_path);
        let mut text = std::fs::read_to_string(&path).unwrap();
        text = text.replace("Mozilla Firefox", "Evil Firefox");
        std::fs::write(&path, text).unwrap();

        let registry = LocalRegistry::open(repo.path()).unwrap();
        let err = registry.manifest(entry).unwrap_err();
        assert!(matches!(err, RepositoryError::ManifestMismatch { .. }));
    }

    #[test]
    fn manifest_cannot_escape_the_registry() {
        let repo = FixtureRepo::new();
        let mut registry = LocalRegistry::open(repo.path()).unwrap();
        let (_, entry) = registry
            .resolve("firefox", Channel::Stable, "x86_64-linux", false)
            .unwrap();
        let mut escape = entry.clone();
        escape.manifest_path = "../../../../etc/hostname".into();
        let err = registry.manifest(&escape).unwrap_err();
        assert!(matches!(
            err,
            RepositoryError::Io { .. } | RepositoryError::ManifestMismatch { .. }
        ));
        // Keep the borrow checker honest about `registry` being mutable-capable.
        let _ = &mut registry;
    }
}
