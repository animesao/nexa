//! What was published, recorded so promotion does not have to rebuild.
//!
//! `publication.json` sits next to the manifest in a repository tree. It is **not** part of the
//! client contract: an installed repository that lacks it is still valid. It exists so that
//! promoting a package from `testing` to `stable` copies the bytes that were tested instead of
//! producing new ones (RFC-009).

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use nexa_manifest::Channel;

use crate::error::{PublishError, io};

/// The record of one published package version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Publication {
    /// Package id.
    pub id: String,
    /// Version string as declared.
    pub version: String,
    /// Channel this publication belongs to.
    pub channel: Channel,
    /// Systems the build supports.
    pub systems: Vec<String>,
    /// Digest of the exact `package.toml` bytes that were published.
    pub manifest_sha256: String,
    /// Build identity: the derivation this artefact came from, when one is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derivation: Option<String>,
    /// Nix store outputs produced by the build, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<PublishedOutput>,
    /// Pinned inputs of the build, copied from the manifest for auditing.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub locked_inputs: BTreeMap<String, String>,
    /// SPDX licence expression.
    pub license: String,
    /// Maintainer, as declared.
    pub maintainer: String,
    /// Who ran the publication.
    pub published_by: String,
    /// When.
    pub published_at: DateTime<Utc>,
}

/// One store output of a build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishedOutput {
    /// Store path.
    pub store_path: String,
    /// SHA-256 of the NAR serialisation, as Nix reports it, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nar_sha256: Option<String>,
    /// Size in bytes, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

impl Publication {
    /// The repository-relative path of the publication record.
    #[must_use]
    pub fn relative_path(id: &str, version: &str) -> String {
        format!("packages/{id}/{version}/publication.json")
    }

    /// Read the record for a package version from a repository tree.
    ///
    /// # Errors
    /// [`PublishError::NotPublished`] when the record is absent, [`PublishError::Io`] otherwise.
    pub fn load(repository: &Path, id: &str, version: &str) -> Result<Self, PublishError> {
        let path = repository.join(Self::relative_path(id, version));
        let body = std::fs::read_to_string(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                PublishError::NotPublished {
                    id: id.to_string(),
                    version: version.to_string(),
                    channel: "any".into(),
                }
            } else {
                io(&path)(error)
            }
        })?;
        serde_json::from_str(&body).map_err(|error| PublishError::Encode {
            what: "publication.json",
            detail: format!("{}: {error}", path.display()),
        })
    }

    /// Write the record next to its manifest.
    ///
    /// # Errors
    /// [`PublishError::Io`] or [`PublishError::Encode`].
    pub fn save(&self, repository: &Path) -> Result<(), PublishError> {
        let path = repository.join(Self::relative_path(&self.id, &self.version));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(io(parent))?;
        }
        let body = serde_json::to_vec_pretty(self).map_err(|error| PublishError::Encode {
            what: "publication.json",
            detail: error.to_string(),
        })?;
        std::fs::write(&path, body).map_err(io(&path))
    }

    /// Whether this record describes the same content as `other`.
    ///
    /// Two publications are "the same package" when the manifest bytes, the outputs and the
    /// systems agree. Channel and timestamps are deliberately excluded: promoting to another
    /// channel is not a content change.
    #[must_use]
    pub fn same_content(&self, other: &Self) -> bool {
        self.manifest_sha256 == other.manifest_sha256
            && self.systems == other.systems
            && self.outputs == other.outputs
    }
}
