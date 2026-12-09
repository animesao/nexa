//! A Nexa catalogue, as a source.
//!
//! One adapter instance serves **one** repository, which is what makes trust meaningful: the
//! official catalogue and a community catalogue are different sources with different ids and
//! different [`TrustLevel`]s, rather than one adapter that would have to guess which repository a
//! candidate came from.
//!
//! # Trust, decided from evidence
//!
//! [`TrustLevel`] is derived in [`CatalogueSource::new`] from two facts Nexa can check:
//!
//! | `RepositoryKind` | `trusted_keyids` | level |
//! |---|---|---|
//! | Official | non-empty | Official |
//! | Community | non-empty | Community |
//! | Local | any | User |
//! | any | empty | Unsigned |
//!
//! A repository that *declares itself* official but has no signing key is `Unsigned`, not
//! `Official`: the declaration is the publisher's claim, and an empty key list is the absence of the
//! thing that would make the claim checkable. That single rule is what stops a community repository
//! from being trusted by editing one field.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

use std::sync::Arc;

use async_trait::async_trait;
use nexa_network::{Fetcher, NetworkError, Url};
use nexa_repository::{ChannelIndex, PackageEntry, RepositoryIndex, RepositoryKind};
use nexa_source::{
    Adapter, Artifact, ArtifactFormat, Candidate, PackageIdentifier, SearchPage, SearchQuery,
    SourceCapabilities, SourceCapability, SourceDescriptor, SourceError, SourceKind, Transport,
    TrustLevel,
};

/// How a catalogue is configured.
#[derive(Debug, Clone)]
pub struct CatalogueConfig {
    /// Channel to read.
    pub channel: String,
    /// The system name used to filter entries (`x86_64-linux`).
    pub system: String,
    /// Whether to read a local directory instead of fetching over HTTP.
    pub local: bool,
    /// Cache validators from the last read, reused so a refresh can be a 304.
    pub conditional: Option<nexa_network::Conditional>,
    /// The architecture this machine reports, for the artifact's stated architecture.
    pub architecture: String,
}

impl CatalogueConfig {
    /// Defaults for a machine, on the stable channel.
    #[must_use]
    pub fn new(system: impl Into<String>, architecture: impl Into<String>) -> Self {
        Self {
            channel: "stable".to_string(),
            system: system.into(),
            local: false,
            conditional: None,
            architecture: architecture.into(),
        }
    }
}

/// Why a catalogue could not be read.
#[derive(Debug, thiserror::Error)]
pub enum CatalogueError {
    /// The index did not parse or did not validate.
    #[error("the catalogue index is not usable: {0}")]
    Index(String),
    /// The transport failed.
    #[error("the catalogue could not be fetched: {0}")]
    Transport(String),
    /// The channel is not served.
    #[error("`{channel}` is not a channel this catalogue serves")]
    NoChannel {
        /// The channel asked for.
        channel: String,
    },
}

/// The trust level a repository earns from its own descriptor.
///
/// Public so `nexa repo add` can show the level *before* the user accepts, which is the difference
/// between informed consent and a warning after the fact.
#[must_use]
pub fn trust_of(index: &RepositoryIndex) -> TrustLevel {
    let signed = !index.trusted_keyids.is_empty();
    match (index.kind, signed) {
        (_, false) => TrustLevel::Unsigned,
        (RepositoryKind::Official, true) => TrustLevel::OfficialTrusted,
        (RepositoryKind::Community, true) => TrustLevel::CommunityTrusted,
        (RepositoryKind::Local, true) => TrustLevel::UserTrusted,
    }
}

/// A configured Nexa catalogue.
#[derive(Debug)]
pub struct CatalogueSource {
    descriptor: SourceDescriptor,
    fetcher: Arc<dyn Fetcher>,
    config: CatalogueConfig,
    base_url: String,
    channel_index: ChannelIndex,
}

impl CatalogueSource {
    /// Build one after the caller has read and validated `repository.json` and the channel index.
    ///
    /// Taking the already-parsed indexes is deliberate: the caller has to validate them (the
    /// repository crate does, with digests) and having this adapter re-read them would be a second
    /// path that could disagree.
    #[must_use]
    pub fn new(
        index: RepositoryIndex,
        channel_index: ChannelIndex,
        fetcher: Arc<dyn Fetcher>,
        config: CatalogueConfig,
    ) -> Self {
        let trust = trust_of(&index);
        let descriptor = SourceDescriptor::new(
            index.id.clone(),
            index.name.clone(),
            SourceKind::Nexa,
            if config.local {
                Transport::Directory
            } else {
                Transport::Http
            },
            SourceCapabilities::from_iter_caps([
                SourceCapability::Detect,
                SourceCapability::Search,
                SourceCapability::Info,
                SourceCapability::Resolve,
                SourceCapability::Download,
            ]),
            trust,
        );
        Self {
            descriptor,
            fetcher,
            config,
            base_url: index.base_url.trim_end_matches('/').to_string(),
            channel_index,
        }
    }

    /// The trust level this catalogue earned.
    #[must_use]
    pub fn trust(&self) -> TrustLevel {
        self.descriptor.trust
    }

    /// Every entry matching a query, before the limit.
    fn matching(&self, text: &str) -> Vec<&PackageEntry> {
        let mut matches: Vec<&PackageEntry> = self
            .channel_index
            .packages
            .iter()
            .filter(|entry| nexa_repository::matches_query(entry, text))
            .filter(|entry| {
                // Architecture filtering belongs here, not in the caller: an entry for another
                // system is not a lower-ranked result, it is not a result.
                entry.systems.is_empty()
                    || entry
                        .systems
                        .iter()
                        .any(|system| system == &self.config.system)
            })
            .collect();
        // Newest first, then by id, so two runs of the same catalogue agree.
        matches.sort_by(|a, b| b.version.cmp(&a.version).then_with(|| a.id.cmp(&b.id)));
        matches
    }

    fn candidate(&self, entry: &PackageEntry) -> Result<Candidate, SourceError> {
        let id =
            PackageIdentifier::simple(SourceKind::Nexa, entry.id.clone()).map_err(|error| {
                SourceError::Invalid {
                    origin: self.descriptor.id.clone(),
                    detail: format!("`{}` is not a usable package id: {error}", entry.id),
                }
            })?;
        let mut warnings = Vec::new();
        let artifact = match (&entry.artefact_path, &entry.artefact_sha256) {
            (Some(path), Some(digest)) => {
                let format = ArtifactFormat::from_file_name(path).unwrap_or(ArtifactFormat::Binary);
                Some(Artifact {
                    file_name: path.rsplit('/').next().unwrap_or(path).to_string(),
                    url: format!("{}/{}", self.base_url, path.trim_start_matches('/')),
                    sha256: Some(digest.clone()),
                    size: entry.artefact_size,
                    format,
                    architecture: self.config.architecture.clone(),
                    libc: None,
                })
            }
            (Some(_), None) => {
                // A path with no digest is a catalogue that cannot be verified. Refusing to offer
                // the artifact stops a download that could not be checked.
                warnings.push(
                    "the catalogue lists an artifact but no digest for it, so it will not be \
                     downloaded"
                        .to_string(),
                );
                None
            }
            _ => None,
        };
        if self.descriptor.trust.requires_consent() {
            warnings.push(format!(
                "this catalogue is {} and its packages are not signed",
                self.descriptor.trust
            ));
        }
        Ok(Candidate {
            id,
            version: entry.version.to_string(),
            summary: entry.summary.clone().unwrap_or_default(),
            architecture: self.config.architecture.clone(),
            trust: self.descriptor.trust,
            artifact,
            source_id: self.descriptor.id.clone(),
            channel: self.config.channel.clone(),
            warnings,
        })
    }
}

#[async_trait]
impl Adapter for CatalogueSource {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    fn available(&self) -> Result<(), SourceError> {
        Ok(())
    }

    async fn search(&self, query: SearchQuery<'_>) -> Result<SearchPage, SourceError> {
        let limit = query.limit.max(1);
        let matches = self.matching(query.text);
        let truncated = matches.len() > limit;
        let mut candidates = Vec::new();
        for entry in matches.into_iter().take(limit) {
            candidates.push(self.candidate(entry)?);
        }
        Ok(SearchPage {
            candidates,
            truncated,
        })
    }

    async fn info(&self, id: &PackageIdentifier) -> Result<Candidate, SourceError> {
        if !id.is_served_by(SourceKind::Nexa, None) {
            return Err(SourceError::NotFound {
                origin: self.descriptor.id.clone(),
                id: id.to_string(),
            });
        }
        let best = self
            .channel_index
            .resolve(id.name(), &self.config.system)
            .or_else(|| self.channel_index.versions(id.name()).into_iter().next())
            .ok_or_else(|| SourceError::NotFound {
                origin: self.descriptor.id.clone(),
                id: id.to_string(),
            })?;
        self.candidate(best)
    }

    async fn download(
        &self,
        candidate: &Candidate,
    ) -> Result<nexa_source::Downloaded, SourceError> {
        let artifact = candidate
            .artifact
            .as_ref()
            .ok_or_else(|| SourceError::NotFound {
                origin: self.descriptor.id.clone(),
                id: format!("{} (no artifact is published for it)", candidate.id),
            })?;
        let url = Url::parse(&artifact.url).map_err(|error| SourceError::Invalid {
            origin: self.descriptor.id.clone(),
            detail: format!("the artifact URL is not usable: {error}"),
        })?;
        let response = self
            .fetcher
            .get(&url, None)
            .await
            .map_err(|error| match error {
                NetworkError::Status { status: 429, .. } => SourceError::RateLimited {
                    origin: self.descriptor.id.clone(),
                    detail: "the catalogue asked for slower requests".into(),
                },
                other => SourceError::Transport {
                    origin: self.descriptor.id.clone(),
                    detail: other.to_string(),
                },
            })?;
        // The digest is checked here, not by the caller: a download that is not verified is not a
        // download Nexa will install from.
        nexa_source::verify_bytes(
            &self.descriptor.id,
            response.body,
            artifact.sha256.as_deref(),
        )
    }

    async fn versions(&self, id: &PackageIdentifier) -> Result<Vec<Candidate>, SourceError> {
        if !id.is_served_by(SourceKind::Nexa, None) {
            return Err(SourceError::NotFound {
                origin: self.descriptor.id.clone(),
                id: id.to_string(),
            });
        }
        let entries = self.channel_index.versions(id.name());
        if entries.is_empty() {
            return Err(SourceError::NotFound {
                origin: self.descriptor.id.clone(),
                id: id.to_string(),
            });
        }
        entries.iter().map(|entry| self.candidate(entry)).collect()
    }
}

/// Read a catalogue's `repository.json` and channel index over HTTP.
///
/// Kept out of the adapter so that the fetch is testable on its own, and so a local directory read
/// (which is what `nexa repo add --path` uses) does not have to pretend to be HTTP.
///
/// # Errors
/// [`CatalogueError`] naming which of the two reads failed and why.
pub async fn fetch_catalogue(
    fetcher: &dyn Fetcher,
    base_url: &str,
    channel: &str,
    conditional: Option<&nexa_network::Conditional>,
) -> Result<(RepositoryIndex, ChannelIndex), CatalogueError> {
    let base = base_url.trim_end_matches('/');
    let descriptor_url = Url::parse(&format!("{base}/repository.json"))
        .map_err(|error| CatalogueError::Transport(format!("bad catalogue URL: {error}")))?;
    let descriptor = fetcher
        .get(&descriptor_url, None)
        .await
        .map_err(|error| describe(&descriptor_url, error))?;
    let index = RepositoryIndex::parse(&String::from_utf8_lossy(&descriptor.body))
        .map_err(|error| CatalogueError::Index(error.to_string()))?;
    let channel_url = Url::parse(&format!("{base}/{channel}/index.json"))
        .map_err(|error| CatalogueError::Transport(format!("bad catalogue URL: {error}")))?;
    let body = fetcher
        .get(&channel_url, conditional)
        .await
        .map_err(|error| describe(&channel_url, error))?;
    let channel_index = ChannelIndex::parse(&String::from_utf8_lossy(&body.body))
        .map_err(|error| CatalogueError::Index(error.to_string()))?;
    Ok((index, channel_index))
}

fn describe(url: &Url, error: NetworkError) -> CatalogueError {
    CatalogueError::Transport(format!("{url}: {error}"))
}

/// Register a catalogue, with a priority that puts the official one ahead of a community one.
///
/// The priority comes from the trust level rather than from configuration order, so two catalogues
/// cannot be reordered into offering a community package when an official one exists.
pub fn register(registry: &mut nexa_source::Registry, source: CatalogueSource) {
    let priority = match source.trust() {
        TrustLevel::OfficialTrusted => 10,
        TrustLevel::CommunityTrusted => 80,
        TrustLevel::UserTrusted => 90,
        TrustLevel::Unsigned => 95,
        TrustLevel::Untrusted => 99,
    };
    registry.register(Box::new(source), priority);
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
    use nexa_network::FetchResponse;

    /// A fetcher that refuses: constructing an adapter must not reach the network, and these
    /// capability tests must not either.
    #[derive(Debug)]
    struct Offline;

    #[async_trait]
    impl Fetcher for Offline {
        async fn get(
            &self,
            url: &Url,
            _conditional: Option<&nexa_network::Conditional>,
        ) -> Result<FetchResponse, NetworkError> {
            Err(NetworkError::Policy {
                url: url.to_string(),
                reason: "this test does not use the network".to_string(),
            })
        }
    }

    use chrono::{TimeZone as _, Utc};
    use nexa_repository::{FORMAT_VERSION, RepositoryKind};

    fn index(kind: RepositoryKind, keyids: &[&str]) -> RepositoryIndex {
        RepositoryIndex {
            format: FORMAT_VERSION,
            id: "catalogue".to_string(),
            name: "A catalogue".to_string(),
            kind,
            base_url: "https://example.org".to_string(),
            channels: vec![nexa_manifest::Channel::Stable],
            trusted_keyids: keyids.iter().map(|key| (*key).to_string()).collect(),
            generated_at: Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap(),
        }
    }

    #[test]
    fn it_does_not_claim_a_capability_it_has_no_method_for() {
        // The contract this asserts is the one the trait can actually keep: every capability a
        // source claims has a method behind it, and the two capabilities with no method are not
        // claimed by anyone.
        //
        // `ValidateCompatibility` and `Verify` both used to appear in adapter capability lists.
        // `ValidateCompatibility` was claimed by all four adapters and backed by nothing; `Verify`
        // was claimed by none but described as though it were implemented. Neither is a per-source
        // question: compatibility is decided centrally by the resolver, and digest checking lives
        // in `download`.
        // Reuses this module's own fixture builder rather than hand-building an index, so the test
        // cannot drift from what a real catalogue looks like.
        let adapter = CatalogueSource::new(
            index(RepositoryKind::Local, &[]),
            ChannelIndex {
                format: FORMAT_VERSION,
                repository: "catalogue".to_string(),
                channel: nexa_manifest::Channel::Stable,
                generated_at: Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap(),
                packages: Vec::new(),
                signature: None,
            },
            Arc::new(Offline),
            CatalogueConfig::new("x86_64-linux", "x86_64"),
        );
        for unbacked in [
            SourceCapability::ValidateCompatibility,
            SourceCapability::Verify,
        ] {
            assert!(
                !adapter.supports(unbacked),
                "`{unbacked}` has no method on `Adapter`, so claiming it is a false claim"
            );
        }
        // And the claim that survives is real: every capability it does claim has a method.
        for claimed in adapter.descriptor().capabilities.iter() {
            assert!(
                !matches!(
                    claimed,
                    SourceCapability::ValidateCompatibility | SourceCapability::Verify
                ),
                "`{claimed}` is claimed with no method behind it"
            );
        }
    }

    #[test]
    fn a_repository_that_declares_itself_official_without_a_key_is_unsigned() {
        // The rule that stops a community repository becoming official by editing one field.
        assert_eq!(
            trust_of(&index(RepositoryKind::Official, &[])),
            TrustLevel::Unsigned
        );
    }

    #[test]
    fn trust_follows_the_kind_once_a_key_exists() {
        assert_eq!(
            trust_of(&index(RepositoryKind::Official, &["key1"])),
            TrustLevel::OfficialTrusted
        );
        assert_eq!(
            trust_of(&index(RepositoryKind::Community, &["key1"])),
            TrustLevel::CommunityTrusted
        );
        assert_eq!(
            trust_of(&index(RepositoryKind::Local, &[])),
            TrustLevel::Unsigned
        );
    }

    #[test]
    fn an_unsigned_catalogue_requires_consent_and_a_community_one_does_not() {
        assert!(trust_of(&index(RepositoryKind::Official, &[])).requires_consent());
        assert!(!trust_of(&index(RepositoryKind::Community, &["k"])).requires_consent());
    }
}
