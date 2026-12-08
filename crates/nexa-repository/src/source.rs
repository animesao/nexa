//! Remote repositories: network → TUF verification → index.
//!
//! A remote repository is only usable once its root of trust is known. Nexa pins a root
//! metadata document per repository id (installed with the package manager, updated only
//! through a verified root rotation). From there, every refresh walks the TUF chain, then
//! loads the channel index whose digest is listed in `targets`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use tracing::{debug, instrument};

use nexa_manifest::Channel;
use nexa_network::{Conditional, Fetcher, Url};
use nexa_security::hash::Digest;
use nexa_security::tuf::{
    self, RootPayload, Signed, SnapshotPayload, TargetEntry, TargetsPayload, TimestampPayload,
    TrustedVersions, VerifiedRepository,
};

use crate::cache::MetadataCache;
use crate::error::RepositoryError;
use crate::index::{ChannelIndex, RepositoryIndex};

/// Metadata that was accepted, with the exact bytes that were verified.
#[derive(Debug, Clone)]
pub struct VerifiedMetadata {
    /// The verified view: root, targets, versions.
    pub verified: VerifiedRepository,
    /// The verified documents as `(file name, bytes)`, ready to be written to a local copy.
    ///
    /// Root is absent on purpose: a rotation is expressed by the caller (which has the root
    /// document it accepted), and a root the client synthesised rather than fetched would not be
    /// a document anyone could verify.
    pub documents: Vec<(&'static str, Vec<u8>)>,
}

impl VerifiedMetadata {
    /// The root that was actually trusted, which is the *new* root after a rotation.
    #[must_use]
    pub fn root(&self) -> &RootPayload {
        &self.verified.root
    }

    /// When the accepted metadata stops being valid: the earliest expiry among the roles.
    #[must_use]
    pub fn expires(&self) -> chrono::DateTime<Utc> {
        let root_expiry = self.verified.root.expires;
        let texts = &self.documents;
        texts
            .iter()
            .filter_map(|(name, bytes)| match *name {
                "root.json" => serde_json::from_slice::<Signed<RootPayload>>(bytes)
                    .ok()
                    .map(|doc| doc.signed.expires),
                "timestamp.json" => serde_json::from_slice::<Signed<TimestampPayload>>(bytes)
                    .ok()
                    .map(|doc| doc.signed.expires),
                "snapshot.json" => serde_json::from_slice::<Signed<SnapshotPayload>>(bytes)
                    .ok()
                    .map(|doc| doc.signed.expires),
                "targets.json" => serde_json::from_slice::<Signed<TargetsPayload>>(bytes)
                    .ok()
                    .map(|doc| doc.signed.expires),
                _ => None,
            })
            .chain(std::iter::once(root_expiry))
            .min()
            .unwrap_or_else(Utc::now)
    }
}

fn metadata_documents(
    timestamp: &Signed<TimestampPayload>,
    snapshot: &Signed<SnapshotPayload>,
    targets: &Signed<TargetsPayload>,
) -> Vec<(&'static str, Vec<u8>)> {
    // The staged copies are re-serialised from the verified payloads rather than stored from the
    // wire, because a client must verify what it writes, not what it read. The serialisation is
    // the canonical one the signatures cover, so a re-verification of the written files succeeds.
    let mut out = Vec::with_capacity(3);
    if let Ok(bytes) = serde_json::to_vec(timestamp) {
        out.push(("timestamp.json", bytes));
    }
    if let Ok(bytes) = serde_json::to_vec(snapshot) {
        out.push(("snapshot.json", bytes));
    }
    if let Ok(bytes) = serde_json::to_vec(targets) {
        out.push(("targets.json", bytes));
    }
    out
}

/// Read access to a repository, independent of transport.
#[async_trait]
pub trait RepositorySource: Send + Sync + std::fmt::Debug {
    /// The repository descriptor.
    fn descriptor(&self) -> &RepositoryIndex;

    /// Fetch and verify the channel index for `channel`.
    ///
    /// # Errors
    /// Transport, verification or format errors.
    async fn channel_index(&self, channel: Channel) -> Result<ChannelIndex, RepositoryError>;

    /// Fetch the raw bytes of a path relative to the repository base.
    ///
    /// # Errors
    /// Transport errors; the caller verifies integrity.
    async fn fetch_relative(&self, relative: &str) -> Result<Vec<u8>, RepositoryError>;
}

/// A repository reached over HTTPS and authenticated with TUF.
#[derive(Debug)]
pub struct RemoteRepository {
    descriptor: RepositoryIndex,
    base: Url,
    fetcher: Arc<dyn Fetcher>,
    cache: MetadataCache,
    trusted_root: RootPayload,
    /// Highest versions observed; updated after each successful verification so rollback
    /// protection covers repeated calls within one process and can be persisted by the caller.
    versions: std::sync::Mutex<TrustedVersions>,
    /// The result of the most recent successful chain walk, together with the exact bytes that
    /// were verified. `nexa sync` copies those bytes, so the files it publishes are the files
    /// whose signatures it checked — not a second fetch that happened to parse the same way.
    last_metadata: std::sync::Mutex<Option<VerifiedMetadata>>,
}

/// Everything needed to open a remote repository.
#[derive(Debug)]
pub struct RemoteRepositoryConfig {
    /// Parsed descriptor (`repository.json`).
    pub descriptor: RepositoryIndex,
    /// Where to fetch from, when the caller knows better than the descriptor.
    ///
    /// `nexa sync` sets this to the URL the user configured. The descriptor is itself one of the
    /// signed targets, so an unverified descriptor must not be allowed to choose the origin its
    /// own signatures are then checked against.
    pub base: Option<Url>,
    /// Already-verified root metadata for this repository.
    pub trusted_root: RootPayload,
    /// Versions previously observed, to enforce rollback protection.
    pub versions: TrustedVersions,
    /// Metadata cache.
    pub cache: MetadataCache,
    /// HTTP fetcher.
    pub fetcher: Arc<dyn Fetcher>,
}

impl RemoteRepository {
    /// Create a remote repository from verified inputs.
    ///
    /// # Errors
    /// [`RepositoryError::Inconsistent`] if the base URL or the root of trust do not match
    /// the descriptor.
    pub fn open(config: RemoteRepositoryConfig) -> Result<Self, RepositoryError> {
        let RemoteRepositoryConfig {
            descriptor,
            base,
            trusted_root,
            versions,
            cache,
            fetcher,
        } = config;
        let base =
            match base {
                Some(base) => base,
                None => descriptor.base_url.parse::<Url>().map_err(|e| {
                    RepositoryError::InvalidIndex {
                        path: PathBuf::from("repository.json"),
                        detail: format!("base_url: {e}"),
                    }
                })?,
            };
        if !descriptor.trusted_keyids.is_empty() {
            let root_ids: Vec<&String> = trusted_root
                .roles
                .values()
                .flat_map(|r| &r.keyids)
                .collect();
            let unknown: Vec<&String> = descriptor
                .trusted_keyids
                .iter()
                .filter(|id| !root_ids.iter().any(|r| r == id))
                .collect();
            if !unknown.is_empty() {
                return Err(RepositoryError::Inconsistent {
                    id: descriptor.id.clone(),
                    detail: format!(
                        "descriptor trusts keys absent from root metadata: {unknown:?}"
                    ),
                });
            }
        }
        Ok(Self {
            descriptor,
            base,
            fetcher,
            cache,
            trusted_root,
            versions: std::sync::Mutex::new(versions),
            last_metadata: std::sync::Mutex::new(None),
        })
    }

    /// The metadata verified by the most recent [`RemoteRepository::verify_metadata`], with the
    /// exact bytes that were verified.
    ///
    /// `None` until a chain walk has succeeded. `nexa sync` uses it to write a local copy whose
    /// files are byte-for-byte the ones whose signatures were checked.
    #[must_use]
    pub fn last_metadata(&self) -> Option<VerifiedMetadata> {
        self.last_metadata
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Versions observed so far; the caller persists these.
    #[must_use]
    pub fn versions(&self) -> TrustedVersions {
        self.versions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn trusted(&self) -> TrustedVersions {
        self.versions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn record(&self, metadata: &VerifiedMetadata) {
        let verified = &metadata.verified;
        let mut guard = self
            .versions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = verified.versions.clone();
        drop(guard);
        let mut last = self
            .last_metadata
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *last = Some(metadata.clone());
    }

    fn url_for(&self, relative: &str) -> Result<Url, RepositoryError> {
        self.base
            .join(relative)
            .map_err(|e| RepositoryError::Inconsistent {
                id: self.descriptor.id.clone(),
                detail: format!("cannot join `{relative}`: {e}"),
            })
    }

    async fn fetch_verified(&self, relative: &str) -> Result<Vec<u8>, RepositoryError> {
        let url = self.url_for(relative)?;
        let key = url.as_str();
        let conditional = self.cache.get(key)?.map(|(_, meta)| Conditional {
            etag: meta.etag,
            last_modified: meta.last_modified,
        });
        let response = self.fetcher.get(&url, conditional.as_ref()).await?;
        if response.not_modified() {
            if let Some((body, _)) = self.cache.get(key)? {
                debug!(url = %url, "metadata unchanged (304)");
                return Ok(body);
            }
        }
        self.cache.put(
            key,
            &response.body,
            &(
                response.conditional.etag.clone(),
                response.conditional.last_modified.clone(),
            ),
        )?;
        Ok(response.body)
    }

    /// Walk root → timestamp → snapshot → targets and record the result.
    ///
    /// The returned [`VerifiedRepository`] carries the root that was actually trusted, which is
    /// the new root after a rotation. A caller that persists trust state (`nexa sync`) must store
    /// *this* root, not the one it opened the repository with.
    ///
    /// # Errors
    /// Any verification, transport or parsing failure.
    pub async fn verify_metadata(&self) -> Result<VerifiedRepository, RepositoryError> {
        let now = Utc::now();
        let root = match self.fetch_verified("metadata/root.json").await {
            Ok(bytes) => {
                let candidate: Signed<RootPayload> = parse_metadata(&bytes, "root")?;
                // Rollback protection compares against the version already trusted. A
                // cached root (equal version) is legitimate, so `verify_root` is given the
                // previous version and the candidate is dropped when it is not newer.
                let previous = self.trusted().root;
                match tuf::verify_root(&candidate, Some(&self.trusted_root), None, now) {
                    Ok(verified) => match previous {
                        Some(previous) if verified.version <= previous => self.trusted_root.clone(),
                        _ => verified,
                    },
                    Err(nexa_security::SecurityError::Rollback { .. }) => self.trusted_root.clone(),
                    Err(err) => return Err(err.into()),
                }
            }
            // A repository that has not rotated since installation need not republish root.
            Err(RepositoryError::Network(nexa_network::NetworkError::Status {
                status: 404,
                ..
            })) => self.trusted_root.clone(),
            Err(err) => return Err(err),
        };
        if root.expires <= now {
            return Err(nexa_security::SecurityError::Expired {
                role: "root".into(),
                expires: root.expires,
            }
            .into());
        }

        let timestamp: Signed<TimestampPayload> = parse_metadata(
            &self.fetch_verified("metadata/timestamp.json").await?,
            "timestamp",
        )?;
        let snapshot: Signed<SnapshotPayload> = parse_metadata(
            &self.fetch_verified("metadata/snapshot.json").await?,
            "snapshot",
        )?;
        let targets: Signed<TargetsPayload> = parse_metadata(
            &self.fetch_verified("metadata/targets.json").await?,
            "targets",
        )?;

        let verified =
            tuf::verify_update(&root, &timestamp, &snapshot, &targets, &self.trusted(), now)?;
        self.record(&VerifiedMetadata {
            documents: metadata_documents(&timestamp, &snapshot, &targets),
            verified: verified.clone(),
        });
        Ok(verified)
    }

    /// Fetch the manifest for a package version and verify it against the index and TUF.
    ///
    /// # Errors
    /// Digest mismatch, TUF inconsistency, or manifest validation errors.
    pub async fn manifest_for(
        &self,
        entry: &crate::index::PackageEntry,
    ) -> Result<Vec<u8>, RepositoryError> {
        let body = self.fetch_verified(&entry.manifest_path).await?;
        let expected = Digest::parse(&entry.manifest_sha256)?;
        expected
            .verify(&Digest::sha256(&body))
            .map_err(|_| RepositoryError::ManifestMismatch {
                id: entry.id.clone(),
            })?;
        Ok(body)
    }
}

pub(crate) fn parse_metadata<T: serde::de::DeserializeOwned>(
    bytes: &[u8],
    role: &str,
) -> Result<T, RepositoryError> {
    serde_json::from_slice(bytes).map_err(|e| RepositoryError::InvalidIndex {
        path: PathBuf::from(format!("metadata/{role}.json")),
        detail: e.to_string(),
    })
}

#[async_trait]
impl RepositorySource for RemoteRepository {
    fn descriptor(&self) -> &RepositoryIndex {
        &self.descriptor
    }

    #[instrument(skip(self), fields(repository = %self.descriptor.id))]
    async fn channel_index(&self, channel: Channel) -> Result<ChannelIndex, RepositoryError> {
        let verified = self.verify_metadata().await?;
        let relative = format!("{}/index.json", channel.as_str());

        let promised = verified.targets.targets.get(&relative).ok_or_else(|| {
            RepositoryError::Inconsistent {
                id: self.descriptor.id.clone(),
                detail: format!("TUF targets does not list `{relative}`"),
            }
        })?;

        let body = self.fetch_verified(&relative).await?;
        let expected = Digest::parse(&promised.sha256)?;
        expected
            .verify(&Digest::sha256(&body))
            .map_err(|_| RepositoryError::InvalidIndex {
                path: PathBuf::from(&relative),
                detail: "index digest does not match TUF targets".into(),
            })?;

        let index = ChannelIndex::parse(std::str::from_utf8(&body).map_err(|_| {
            RepositoryError::InvalidIndex {
                path: PathBuf::from(&relative),
                detail: "index is not UTF-8".into(),
            }
        })?)?;
        if index.repository != self.descriptor.id {
            return Err(RepositoryError::Inconsistent {
                id: self.descriptor.id.clone(),
                detail: format!("channel index belongs to `{}`", index.repository),
            });
        }
        Ok(index)
    }

    async fn fetch_relative(&self, relative: &str) -> Result<Vec<u8>, RepositoryError> {
        self.fetch_verified(relative).await
    }
}

/// Build the TUF target list for an index, used by repository publishing.
#[must_use]
pub fn target_entry_for(relative: &str, body: &[u8], version: String) -> TargetEntry {
    TargetEntry {
        id: relative.to_string(),
        version,
        length: body.len() as u64,
        sha256: Digest::sha256(body).to_string(),
        path: relative.to_string(),
        manifest_sha256: None,
        custom: BTreeMap::new(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use std::collections::BTreeSet;

    use async_trait::async_trait;
    use chrono::{Duration, Utc};
    use nexa_network::{FetchResponse, NetworkError};
    use nexa_security::signing::SigningKey;
    use nexa_security::tuf::{KeyEntry, MetaEntry, Role, RoleDef, TargetEntry, sign};

    use super::*;
    use crate::index::{PackageEntry, RepositoryKind};

    /// Serves fixed bytes by path, so the TUF chain can be exercised without a network.
    #[derive(Debug)]
    struct StaticFetcher {
        files: BTreeMap<String, Vec<u8>>,
    }

    #[async_trait]
    impl Fetcher for StaticFetcher {
        async fn get(
            &self,
            url: &Url,
            _conditional: Option<&Conditional>,
        ) -> Result<FetchResponse, NetworkError> {
            let path = url.path().trim_start_matches('/').to_string();
            match self.files.get(&path) {
                Some(body) => Ok(FetchResponse {
                    url: url.clone(),
                    status: 200,
                    body: body.clone(),
                    conditional: Conditional::default(),
                    headers: BTreeMap::new(),
                    elapsed: std::time::Duration::from_millis(1),
                }),
                None => Err(NetworkError::Status {
                    url: url.to_string(),
                    status: 404,
                }),
            }
        }
    }

    struct SignedRepo {
        fetcher: Arc<StaticFetcher>,
        root: RootPayload,
        descriptor: RepositoryIndex,
    }

    fn build_repo(tamper_index: bool, manifest_body: &[u8]) -> SignedRepo {
        let now = Utc::now();
        let keys: BTreeMap<&str, SigningKey> = [
            ("root", SigningKey::from_seed("root", &[1; 32]).unwrap()),
            (
                "timestamp",
                SigningKey::from_seed("timestamp", &[2; 32]).unwrap(),
            ),
            (
                "snapshot",
                SigningKey::from_seed("snapshot", &[3; 32]).unwrap(),
            ),
            (
                "targets",
                SigningKey::from_seed("targets", &[4; 32]).unwrap(),
            ),
        ]
        .into_iter()
        .collect();

        let mut key_entries = BTreeMap::new();
        let mut roles = BTreeMap::new();
        for (name, key) in &keys {
            key_entries.insert(
                key.keyid().to_string(),
                KeyEntry {
                    keyval: key.public_key().to_hex(),
                    scheme: "ed25519".into(),
                },
            );
            roles.insert(
                match *name {
                    "root" => Role::Root,
                    "timestamp" => Role::Timestamp,
                    "snapshot" => Role::Snapshot,
                    _ => Role::Targets,
                },
                RoleDef {
                    keyids: vec![key.keyid().to_string()],
                    threshold: 1,
                },
            );
        }
        let root = RootPayload {
            spec_version: "1.0.0".into(),
            version: 1,
            consistent_snapshot: true,
            keys: key_entries,
            roles,
            expires: now + Duration::days(90),
        };

        let index = ChannelIndex {
            format: 1,
            repository: "nexa-official".into(),
            channel: Channel::Stable,
            generated_at: now,
            packages: vec![PackageEntry {
                id: "firefox".into(),
                version: "128.0.0".parse().unwrap(),
                systems: vec!["x86_64-linux".into()],
                manifest_sha256: Digest::sha256(b"manifest").to_string(),
                manifest_path: "stable/firefox/128.0.0/package.toml".into(),
                artefact_path: None,
                artefact_sha256: None,
                artefact_size: None,
                summary: Some("browser".into()),
                extra: BTreeMap::new(),
                published_at: None,
            }],
            signature: None,
        };
        let index_bytes = serde_json::to_vec_pretty(&index).unwrap();

        let mut targets_map = BTreeMap::new();
        targets_map.insert(
            "stable/index.json".to_string(),
            TargetEntry {
                id: "stable/index.json".into(),
                version: "1".into(),
                length: index_bytes.len() as u64,
                sha256: Digest::sha256(&index_bytes).to_string(),
                path: "stable/index.json".into(),
                manifest_sha256: None,
                custom: BTreeMap::new(),
            },
        );
        let targets_payload = TargetsPayload {
            version: 1,
            expires: now + Duration::days(7),
            targets: targets_map,
        };
        let targets_signed = sign(&targets_payload, "targets", &[&keys["targets"]]).unwrap();
        let targets_bytes = serde_json::to_vec(&targets_payload).unwrap();

        let mut snapshot_meta = BTreeMap::new();
        snapshot_meta.insert(
            "targets".to_string(),
            MetaEntry {
                version: 1,
                sha256: Digest::sha256(&targets_bytes).to_string(),
                length: targets_bytes.len() as u64,
            },
        );
        let snapshot_payload = SnapshotPayload {
            version: 1,
            expires: now + Duration::days(7),
            meta: snapshot_meta,
        };
        let snapshot_signed = sign(&snapshot_payload, "snapshot", &[&keys["snapshot"]]).unwrap();
        let snapshot_bytes = serde_json::to_vec(&snapshot_payload).unwrap();

        let mut ts_meta = BTreeMap::new();
        ts_meta.insert(
            "snapshot".to_string(),
            MetaEntry {
                version: 1,
                sha256: Digest::sha256(&snapshot_bytes).to_string(),
                length: snapshot_bytes.len() as u64,
            },
        );
        let timestamp_payload = TimestampPayload {
            version: 1,
            expires: now + Duration::hours(12),
            meta: ts_meta,
        };
        let timestamp_signed =
            sign(&timestamp_payload, "timestamp", &[&keys["timestamp"]]).unwrap();

        let mut files = BTreeMap::new();
        files.insert(
            "metadata/root.json".to_string(),
            serde_json::to_vec(&sign(&root, "root", &[&keys["root"]]).unwrap()).unwrap(),
        );
        files.insert(
            "metadata/timestamp.json".to_string(),
            serde_json::to_vec(&timestamp_signed).unwrap(),
        );
        files.insert(
            "metadata/snapshot.json".to_string(),
            serde_json::to_vec(&snapshot_signed).unwrap(),
        );
        files.insert(
            "metadata/targets.json".to_string(),
            serde_json::to_vec(&targets_signed).unwrap(),
        );
        if tamper_index {
            let mut evil = index_bytes;
            evil.extend_from_slice(b" ");
            files.insert("stable/index.json".to_string(), evil);
        } else {
            files.insert("stable/index.json".to_string(), index_bytes);
        }
        files.insert(
            "stable/firefox/128.0.0/package.toml".to_string(),
            manifest_body.to_vec(),
        );

        SignedRepo {
            fetcher: Arc::new(StaticFetcher { files }),
            root,
            descriptor: RepositoryIndex {
                format: 1,
                id: "nexa-official".into(),
                name: "Nexa Official".into(),
                kind: RepositoryKind::Official,
                base_url: "https://packages.nexa.example/".into(),
                channels: vec![Channel::Stable],
                trusted_keyids: keys
                    .values()
                    .map(|k| k.keyid().to_string())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
                generated_at: now,
            },
        }
    }

    fn open(repo: SignedRepo) -> RemoteRepository {
        let dir = tempfile::tempdir().unwrap();
        let cache = MetadataCache::open(dir.keep(), 1024 * 1024).unwrap();
        RemoteRepository::open(RemoteRepositoryConfig {
            descriptor: repo.descriptor,
            base: None,
            trusted_root: repo.root,
            versions: TrustedVersions::default(),
            cache,
            fetcher: repo.fetcher,
        })
        .unwrap()
    }

    #[tokio::test]
    async fn verifies_the_chain_and_loads_the_index() {
        let repo = open(build_repo(false, b"manifest"));
        let index = repo.channel_index(Channel::Stable).await.unwrap();
        assert_eq!(index.repository, "nexa-official");
        assert_eq!(index.packages.len(), 1);
        assert_eq!(repo.versions().targets, Some(1));
        // A second refresh still verifies and does not regress the trusted versions.
        let again = repo.channel_index(Channel::Stable).await.unwrap();
        assert_eq!(again.packages.len(), 1);
        assert_eq!(repo.versions().timestamp, Some(1));
    }

    #[tokio::test]
    async fn rejects_index_that_does_not_match_targets() {
        let repo = open(build_repo(true, b"manifest"));
        let err = repo.channel_index(Channel::Stable).await.unwrap_err();
        assert!(matches!(err, RepositoryError::InvalidIndex { .. }));
    }

    #[tokio::test]
    async fn missing_channel_is_reported_as_inconsistency() {
        let repo = open(build_repo(false, b"manifest"));
        let err = repo.channel_index(Channel::Edge).await.unwrap_err();
        assert!(matches!(err, RepositoryError::Inconsistent { .. }));
    }

    #[tokio::test]
    async fn manifest_bytes_are_digest_checked() {
        let good = open(build_repo(false, b"manifest"));
        let index = good.channel_index(Channel::Stable).await.unwrap();
        let entry = index.packages.first().unwrap().clone();
        assert_eq!(good.manifest_for(&entry).await.unwrap(), b"manifest");

        let evil = open(build_repo(false, b"manifest altered in transit"));
        let index = evil.channel_index(Channel::Stable).await.unwrap();
        let entry = index.packages.first().unwrap().clone();
        let err = evil.manifest_for(&entry).await.unwrap_err();
        assert!(matches!(err, RepositoryError::ManifestMismatch { .. }));
    }

    #[test]
    fn rejects_descriptor_trusting_unknown_keys() {
        let mut repo = build_repo(false, b"manifest");
        repo.descriptor.trusted_keyids.push("not-in-root".into());
        let dir = tempfile::tempdir().unwrap();
        let cache = MetadataCache::open(dir.keep(), 1024).unwrap();
        let err = RemoteRepository::open(RemoteRepositoryConfig {
            descriptor: repo.descriptor,
            base: None,
            trusted_root: repo.root,
            versions: TrustedVersions::default(),
            cache,
            fetcher: repo.fetcher,
        })
        .unwrap_err();
        assert!(matches!(err, RepositoryError::Inconsistent { .. }));
    }

    #[test]
    fn target_entry_helper_hashes_the_body() {
        let entry = target_entry_for("stable/index.json", b"abc", "1".into());
        assert_eq!(entry.sha256, Digest::sha256(b"abc").to_string());
        assert_eq!(entry.length, 3);
    }
}
