//! Reading and writing a repository tree on behalf of the publisher.
//!
//! Only the publisher's side lives here. Clients open the same tree through
//! `nexa_repository::LocalRegistry` (unsigned) or `RemoteRepository` (TUF-verified), so anything
//! this module writes has to satisfy those readers — and the pipeline proves it does by reading
//! its own output back with the client code before reporting success.

use std::path::{Path, PathBuf};

use chrono::Utc;

use nexa_manifest::Channel;
use nexa_repository::index::{ChannelIndex, PackageEntry, RepositoryIndex, RepositoryKind};
use nexa_security::hash::Digest;

use crate::error::{PublishError, io};

/// One path component that is about to be written into a repository tree.
///
/// Repositories are served by a web server, so a component that contains a separator, a parent
/// reference or a character a shell would interpret is a path traversal waiting to happen. The
/// type is built only from validated input, and the repository writer takes nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathSegment(String);

impl PathSegment {
    /// Accept a component that is safe to use as one directory or file name.
    ///
    /// # Errors
    /// [`PublishError::Refused`] naming the offending text.
    pub fn parse(id: &str, raw: &str) -> Result<Self, PublishError> {
        let refuse = |why: &str| PublishError::Refused {
            id: id.to_string(),
            reason: format!("`{raw}` cannot be a path component: {why}"),
        };
        if raw.is_empty() {
            return Err(refuse("it is empty"));
        }
        if raw.len() > 128 {
            return Err(refuse("it is longer than 128 bytes"));
        }
        if raw == "." || raw == ".." {
            return Err(refuse("it refers to its parent directory"));
        }
        for byte in raw.bytes() {
            let safe = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'+' | b'.');
            if !safe {
                return Err(refuse(
                    "it may contain only a-z, A-Z, 0-9, '.', '+', '-' and '_'",
                ));
            }
        }
        Ok(Self(raw.to_string()))
    }

    /// The component.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for PathSegment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// An on-disk repository the publisher owns.
#[derive(Debug, Clone)]
pub struct Repository {
    root: PathBuf,
}

impl Repository {
    /// Open an existing repository tree.
    ///
    /// # Errors
    /// [`PublishError::Missing`] when `repository.json` is absent, or a parse error.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, PublishError> {
        let root = root.into();
        let descriptor = root.join("repository.json");
        if !descriptor.exists() {
            return Err(PublishError::Missing {
                path: descriptor,
                what: "a repository descriptor (`repository.json`)".into(),
            });
        }
        Ok(Self { root })
    }

    /// Create a repository tree, refusing to overwrite an existing descriptor.
    ///
    /// # Errors
    /// [`PublishError::Refused`] when the tree already holds a repository, or I/O failure.
    pub fn create(
        root: impl Into<PathBuf>,
        id: &str,
        name: &str,
        kind: RepositoryKind,
        base_url: &str,
        channels: &[Channel],
    ) -> Result<Self, PublishError> {
        let root = root.into();
        let descriptor_path = root.join("repository.json");
        if descriptor_path.exists() {
            return Err(PublishError::Refused {
                id: id.to_string(),
                reason: format!(
                    "{} already holds a repository; refusing to overwrite it",
                    root.display()
                ),
            });
        }
        if channels.is_empty() {
            return Err(PublishError::Refused {
                id: id.to_string(),
                reason: "a repository must serve at least one channel".into(),
            });
        }
        std::fs::create_dir_all(&root).map_err(io(&root))?;
        let repository = Self { root };
        let descriptor = RepositoryIndex {
            format: nexa_repository::index::FORMAT_VERSION,
            id: id.to_string(),
            name: name.to_string(),
            kind,
            base_url: base_url.to_string(),
            channels: channels.to_vec(),
            trusted_keyids: Vec::new(),
            generated_at: Utc::now(),
        };
        repository.write_descriptor(&descriptor)?;
        for channel in channels {
            // Start every channel with an empty, valid index so a client can read the
            // repository before anything is published to it.
            let index = ChannelIndex {
                format: nexa_repository::index::FORMAT_VERSION,
                repository: id.to_string(),
                channel: *channel,
                generated_at: Utc::now(),
                packages: Vec::new(),
                signature: None,
            };
            repository.write_channel_index(&index)?;
        }
        Ok(repository)
    }

    /// Root directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Check that a relative path stays inside this repository.
    ///
    /// # Errors
    /// [`PublishError::Refused`] when the path is absolute or escapes the root.
    pub fn require_inside(&self, id: &str, relative: &str) -> Result<PathBuf, PublishError> {
        use std::path::Component;
        let refuse = |why: &str| PublishError::Refused {
            id: id.to_string(),
            reason: format!("`{relative}` is not inside the repository: {why}"),
        };
        let path = std::path::Path::new(relative);
        if path.is_absolute() {
            return Err(refuse("it is absolute"));
        }
        for component in path.components() {
            match component {
                Component::Normal(_) | Component::CurDir => {}
                Component::ParentDir => return Err(refuse("it climbs out with `..`")),
                Component::RootDir | Component::Prefix(_) => {
                    return Err(refuse("it has a root component"));
                }
            }
        }
        Ok(self.root.join(path))
    }

    /// The parsed descriptor.
    ///
    /// # Errors
    /// Parse errors.
    pub fn descriptor(&self) -> Result<RepositoryIndex, PublishError> {
        let path = self.root.join("repository.json");
        let text = std::fs::read_to_string(&path).map_err(io(&path))?;
        RepositoryIndex::parse(&text).map_err(PublishError::Repository)
    }

    /// Write the descriptor.
    ///
    /// # Errors
    /// I/O or serialisation failure.
    pub fn write_descriptor(&self, descriptor: &RepositoryIndex) -> Result<(), PublishError> {
        let path = self.root.join("repository.json");
        let body = serde_json::to_vec_pretty(descriptor).map_err(|error| PublishError::Encode {
            what: "repository.json",
            detail: error.to_string(),
        })?;
        std::fs::write(&path, body).map_err(io(&path))
    }

    /// Read a channel index.
    ///
    /// # Errors
    /// [`PublishError::Missing`] when the channel is not served, or a parse error.
    pub fn channel_index(&self, channel: Channel) -> Result<ChannelIndex, PublishError> {
        let path = self.root.join(channel.as_str()).join("index.json");
        if !path.exists() {
            return Err(PublishError::Missing {
                path,
                what: format!("a `{}` channel index", channel.as_str()),
            });
        }
        ChannelIndex::load(&self.root, channel).map_err(PublishError::Repository)
    }

    /// Write a channel index.
    ///
    /// # Errors
    /// I/O or serialisation failure.
    pub fn write_channel_index(&self, index: &ChannelIndex) -> Result<(), PublishError> {
        let dir = self.root.join(index.channel.as_str());
        std::fs::create_dir_all(&dir).map_err(io(&dir))?;
        let path = dir.join("index.json");
        let body = serde_json::to_vec_pretty(index).map_err(|error| PublishError::Encode {
            what: "index.json",
            detail: error.to_string(),
        })?;
        // Validate before writing: never put an index on disk that a client would reject.
        ChannelIndex::parse(std::str::from_utf8(&body).unwrap_or_default())
            .map_err(PublishError::Repository)?;
        std::fs::write(&path, body).map_err(io(&path))
    }

    /// Write a package manifest and return the index entry describing it.
    ///
    /// # Errors
    /// I/O failure or a manifest that does not validate.
    pub fn write_manifest(
        &self,
        manifest: &nexa_manifest::Manifest,
        text: &str,
    ) -> Result<PackageEntry, PublishError> {
        let id = manifest.package.id.to_string();
        let version = manifest.package.version.to_string();
        // A parsed `PackageId` is already restricted to `a-z0-9-`, and a semver has no
        // separators, but the check is here as well: the writer refuses unsafe input rather than
        // relying on every future caller to have validated it first.
        let id_segment = PathSegment::parse(&id, &id)?;
        let version_segment = PathSegment::parse(&id, &version)?;
        let relative = manifest_path(&id_segment, &version_segment);
        let path = self.root.join(&relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(io(parent))?;
        }
        // The manifest is stored exactly as published: its digest is what the index names, so
        // re-formatting it would break the promise before it is even made.
        std::fs::write(&path, text).map_err(io(&path))?;
        Ok(PackageEntry {
            id,
            version: manifest.package.version.clone(),
            systems: manifest.compatibility.systems.clone(),
            manifest_sha256: Digest::sha256(text.as_bytes()).to_string(),
            manifest_path: relative,
            artefact_path: None,
            artefact_sha256: None,
            artefact_size: None,
            summary: Some(manifest.package.description.clone()),
            extra: std::collections::BTreeMap::new(),
            published_at: Some(Utc::now()),
        })
    }

    /// Insert or replace an entry in a channel index and write it back.
    ///
    /// Returns whether the index changed, so the caller can report an idempotent no-op honestly.
    ///
    /// # Errors
    /// [`PublishError::AlreadyPublished`] when the same version is present with different
    /// content; I/O or validation failures otherwise.
    pub fn upsert_entry(
        &self,
        channel: Channel,
        entry: PackageEntry,
    ) -> Result<bool, PublishError> {
        let mut index = self.channel_index(channel)?;
        let duplicate = index
            .packages
            .iter()
            .position(|existing| existing.id == entry.id && existing.version == entry.version);
        match duplicate {
            Some(position) => {
                let existing =
                    index
                        .packages
                        .get(position)
                        .ok_or_else(|| PublishError::Refused {
                            id: entry.id.clone(),
                            reason: "the index changed while it was being read".into(),
                        })?;
                if existing.manifest_sha256 == entry.manifest_sha256
                    && existing.systems == entry.systems
                {
                    // Identical republication: succeed without touching the file.
                    return Ok(false);
                }
                return Err(PublishError::AlreadyPublished {
                    id: entry.id,
                    version: entry.version.to_string(),
                    channel: channel.as_str().to_string(),
                });
            }
            None => {
                index.packages.push(entry);
            }
        }
        index.generated_at = Utc::now();
        self.write_channel_index(&index)?;
        Ok(true)
    }

    /// Remove an entry from a channel index.
    ///
    /// # Errors
    /// I/O or validation failures.
    pub fn remove_entry(
        &self,
        channel: Channel,
        id: &str,
        version: &str,
    ) -> Result<bool, PublishError> {
        let mut index = self.channel_index(channel)?;
        let before = index.packages.len();
        index
            .packages
            .retain(|entry| !(entry.id == id && entry.version.to_string() == version));
        if index.packages.len() == before {
            return Ok(false);
        }
        index.generated_at = Utc::now();
        self.write_channel_index(&index)?;
        Ok(true)
    }

    /// Every entry across every channel this repository serves.
    ///
    /// # Errors
    /// Parse failures.
    /// Every entry in every channel, without assuming different channels agree on a package.
    ///
    /// Promotion moves an entry from one channel to another, so the same id and version appear
    /// twice with identical content. The metadata needs both appearances: a targets document has
    /// one entry per path, and the path is the manifest, which promotion does not copy.
    pub fn all_entries(&self) -> Result<Vec<(Channel, PackageEntry)>, PublishError> {
        let descriptor = self.descriptor()?;
        let mut out = Vec::new();
        for channel in &descriptor.channels {
            let index = self.channel_index(*channel)?;
            for entry in index.packages {
                out.push((*channel, entry));
            }
        }
        Ok(out)
    }
}

/// `packages/<id>/<version>/package.toml`, the only manifest path the publisher writes.
fn manifest_path(id: &PathSegment, version: &PathSegment) -> String {
    format!("packages/{id}/{version}/package.toml")
}
