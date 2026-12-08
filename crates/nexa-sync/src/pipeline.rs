//! The sync itself: verify, then copy, then swap.
//!
//! The order is the security property. Nexa walks the TUF chain first and refuses to write
//! anything if any check fails; only verified metadata is copied; each copied file is checked
//! against the digest the signed targets promised before it lands in the staging directory; and
//! the staging directory replaces the live one in a single rename. A failure at any point leaves
//! the previous verified copy exactly as it was.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use tracing::{debug, info, instrument};

use nexa_manifest::Channel;
use nexa_network::{Fetcher, HttpFetcher, Url};
use nexa_repository::accept_first_root;
use nexa_repository::cache::MetadataCache;
use nexa_repository::index::RepositoryIndex;
use nexa_repository::source::{RemoteRepository, RemoteRepositoryConfig, VerifiedMetadata};
use nexa_repository::trust::root_fingerprint;
use nexa_security::hash::Digest;
use nexa_security::tuf::{RootPayload, Signed, TrustedVersions};
use nexa_state::RepositoryRecord;

use crate::error::SyncError;
use crate::fetcher::FileFetcher;
use crate::store::{RECORD_NAME, Store, SyncRecord, VerifiedCopy, write_file};
use crate::trust::TrustState;

/// What to sync and how.
#[derive(Debug, Clone)]
pub struct SyncRequest {
    /// The registered repository.
    pub repository: RepositoryRecord,
    /// Whether to re-fetch even when the local copy is fresh.
    pub refresh: bool,
    /// Additional root fingerprints to accept for the first root.
    pub pinned_fingerprints: Vec<String>,
    /// Accept the first root without a pin (explicit user consent only).
    pub trust_on_first_use: bool,
    /// Maximum accepted size of one downloaded file.
    pub max_body_bytes: u64,
    /// Where copies live.
    pub store: Store,
}

/// What a sync did.
#[derive(Debug, Clone)]
pub struct SyncOutcome {
    /// Repository id.
    pub id: String,
    /// Whether the local copy changed. `false` means the remote was unchanged.
    pub changed: bool,
    /// Whether a new root of trust was adopted in this run.
    pub root_rotated: bool,
    /// Root fingerprint that is now trusted.
    pub root_fingerprint: String,
    /// When the copy was refreshed.
    pub synced_at: DateTime<Utc>,
    /// When the metadata stops being valid.
    pub expires: DateTime<Utc>,
    /// Versions accepted.
    pub versions: TrustedVersions,
    /// Channels present in the copy.
    pub channels: Vec<Channel>,
    /// Number of files in the copy.
    pub files: usize,
    /// Total bytes in the copy.
    pub bytes: u64,
    /// Whether the previous copy was already at these versions (a no-op refresh).
    pub up_to_date: bool,
    /// The trust state to persist, so the next sync chains from the root this one accepted.
    pub trust: nexa_state::RepositoryTrust,
}

/// Build the transport a URL authorises, refusing anything Nexa will not speak.
///
/// `https` always. `file` for a local mirror. `http` only for a loopback host *and* only when the
/// caller opted in, which is what lets the integration tests run a real HTTP server without ever
/// weakening the rule for a real repository.
///
/// # Errors
/// [`SyncError::Url`] for any other scheme or an unparseable URL.
pub fn fetcher_for(
    id: &str,
    url: &str,
    max_body_bytes: u64,
    allow_plaintext_loopback: bool,
) -> Result<(Arc<dyn Fetcher>, Url), SyncError> {
    let mut parsed = Url::parse(url).map_err(|e| SyncError::Url {
        id: id.to_string(),
        url: url.to_string(),
        detail: e.to_string(),
    })?;
    if !parsed.path().ends_with('/') {
        // Relative joins treat the last segment as a file name; a repository URL is a directory.
        let path = format!("{}/", parsed.path());
        parsed.set_path(&path);
    }
    match parsed.scheme() {
        "file" => {
            let root = crate::fetcher::directory_of(&parsed)?;
            let fetcher = FileFetcher::new(&root)?;
            Ok((Arc::new(fetcher), parsed))
        }
        "https" => {
            let policy = nexa_network::FetchPolicy {
                max_body_bytes,
                request_timeout: crate::fetcher::default_request_timeout(),
                ..nexa_network::FetchPolicy::default()
            };
            Ok((Arc::new(HttpFetcher::new(policy)?), parsed))
        }
        "http" if allow_plaintext_loopback => {
            let policy = nexa_network::FetchPolicy {
                max_body_bytes,
                request_timeout: crate::fetcher::default_request_timeout(),
                allow_plaintext_loopback: true,
                retries: 1,
                ..nexa_network::FetchPolicy::default()
            };
            Ok((Arc::new(HttpFetcher::new(policy)?), parsed))
        }
        scheme => Err(SyncError::Url {
            id: id.to_string(),
            url: url.to_string(),
            detail: format!(
                "scheme `{scheme}` is not supported; repositories are fetched over https, or \
                 from a local mirror with file://"
            ),
        }),
    }
}

/// Synchronise one repository.
///
/// # Errors
/// Any trust, verification, transport, or I/O failure. On failure the previous copy is untouched.
#[instrument(skip(request), fields(repository = %request.repository.id))]
pub async fn sync(request: &SyncRequest) -> Result<SyncOutcome, SyncError> {
    let id = request.repository.id.clone();
    request.store.recover(&id)?;

    let (fetcher, base) = fetcher_for(&id, &request.repository.url, request.max_body_bytes, true)?;

    let cached = request.store.current(&id)?;
    let state = match &cached {
        Some(copy) => {
            let record = copy.record();
            let mut state = TrustState {
                versions: record.versions.clone(),
                fetched_at: Some(record.synced_at),
                pinned_fingerprints: request.pinned_fingerprints.clone(),
                trust_on_first_use: request.trust_on_first_use,
                ..TrustState::default()
            };
            // The root that verified the live copy is stored beside it; that is the root the next
            // update must chain from.
            state.root = Some(read_root(copy.directory())?);
            state
        }
        None => TrustState {
            pinned_fingerprints: request.pinned_fingerprints.clone(),
            trust_on_first_use: request.trust_on_first_use,
            ..TrustState::default()
        },
    };

    if let Some(copy) = &cached
        && !request.refresh
    {
        // Fresh enough to keep: the metadata was verified within its validity window. A sync that
        // was asked for explicitly still fetches (it is how a user asks "is there anything new"),
        // but `nexa sync --all` on a schedule does not hammer a repository it already trusts.
        let age = copy.age(Utc::now());
        if !copy.is_expired(Utc::now()) && age < chrono::Duration::hours(1) {
            debug!(repository = %id, age_secs = age.num_seconds(), "local copy is fresh");
            return Ok(outcome_of(copy, false, false, true));
        }
    }

    // Verify the chain before touching the file system. `trusted_root` is the root the last
    // successful sync accepted; `None` means this is the first sync of this repository.
    let body_reader = BodyReader {
        id: id.clone(),
        fetcher: fetcher.clone(),
        base: base.clone(),
        max_body_bytes: request.max_body_bytes,
        cache: open_cache(&request.store, &id)?,
    };

    let descriptor = fetch_descriptor(&body_reader, &id).await?;

    let (trusted_root, first_use) = match state.root.clone() {
        Some(root) => (root, None),
        None => {
            let bytes = body_reader.read("metadata/root.json").await?;
            let candidate: Signed<RootPayload> = parse(&bytes, "root")?;
            let first_use = accept_first_root(
                &candidate.signed,
                &state.pinned_fingerprints,
                state.trust_on_first_use,
            )
            .map_err(|refusal| SyncError::Untrusted {
                id: id.clone(),
                source: refusal,
            })?;
            (candidate.signed, Some(first_use))
        }
    };

    let remote = RemoteRepository::open(RemoteRepositoryConfig {
        descriptor: descriptor.clone(),
        base: Some(base.clone()),
        trusted_root: trusted_root.clone(),
        versions: state.versions.clone(),
        cache: open_cache(&request.store, &id)?,
        fetcher: fetcher.clone(),
    })?;
    let verified = remote.verify_metadata().await?;
    let metadata = remote
        .last_metadata()
        .ok_or_else(|| SyncError::Inconsistent {
            id: id.clone(),
            detail: "the chain verified but no metadata was recorded".into(),
        })?;

    // A rotation is a change of *keys*, not a new version of the same document: the publisher
    // re-signs root metadata on every publication, so its version moves constantly. What must be
    // reported — and is what a user cares about — is that the set of keys that can sign for this
    // repository changed.
    let root_rotated = root_fingerprint(&verified.root) != root_fingerprint(&trusted_root);
    if first_use.is_some() && root_rotated {
        // A first sync cannot also be a rotation; the accepted root *is* the new root.
        tracing::debug!(repository = %id, "first root accepted");
    }

    let _staged = stage_copy(
        &request.store,
        &id,
        &body_reader,
        &descriptor,
        &metadata,
        &request.repository,
    )
    .await?;

    let store = &request.store;
    let directory = store.commit(&id)?;
    let copy = VerifiedCopy::open(directory, &id)?;
    let mut outcome = outcome_of(&copy, true, root_rotated, false);
    outcome.trust = TrustState {
        root: Some(read_root(copy.directory())?),
        versions: outcome.versions.clone(),
        pinned_fingerprints: state.pinned_fingerprints.clone(),
        fetched_at: Some(outcome.synced_at),
        trust_on_first_use: state.trust_on_first_use,
    }
    .encode()?;
    info!(
        repository = %id,
        files = outcome.files,
        bytes = outcome.bytes,
        "repository synced"
    );
    Ok(outcome)
}

/// Synchronise several repositories.
///
/// Repositories are synced one at a time, in the order given, because a failure must stop the
/// batch with a clear name attached to it. The batch is not atomic across repositories — each one
/// keeps its own last good copy — and the returned vector reports what succeeded before the error.
///
/// # Errors
/// The first failure, with the outcomes collected so far returned alongside it.
pub async fn sync_all(requests: &[SyncRequest]) -> (Vec<SyncOutcome>, Option<SyncError>) {
    let mut outcomes = Vec::new();
    for request in requests {
        match sync(request).await {
            Ok(outcome) => outcomes.push(outcome),
            Err(error) => return (outcomes, Some(error)),
        }
    }
    (outcomes, None)
}

/// Read a repository without the network.
///
/// # Errors
/// [`SyncError::OfflineMissing`] or [`SyncError::OfflineExpired`], plus format errors in the copy.
pub fn offline(
    store: &Store,
    id: &str,
    now: DateTime<Utc>,
    allow_expired: bool,
) -> Result<VerifiedCopy, SyncError> {
    let copy = store.require_current(id)?;
    if !allow_expired && copy.is_expired(now) {
        return Err(SyncError::OfflineExpired {
            id: id.to_string(),
            expired: copy.record().expires,
        });
    }
    Ok(copy)
}

/// Open (creating if needed) the small HTTP cache beside a repository's copies.
///
/// It holds conditional-request validators and the bytes of files that were already verified, so a
/// re-run does not download a repository twice. `nexa sync` never *reads* from it without
/// verifying: the cache is an optimisation, not a source of truth.
fn open_cache(store: &Store, id: &str) -> Result<MetadataCache, SyncError> {
    let root = store.repository_dir(id).join("http-cache");
    MetadataCache::open(root, nexa_repository::cache::DEFAULT_CACHE_LIMIT).map_err(SyncError::from)
}

struct BodyReader {
    id: String,
    fetcher: Arc<dyn Fetcher>,
    base: Url,
    max_body_bytes: u64,
    cache: MetadataCache,
}

impl BodyReader {
    async fn read(&self, relative: &str) -> Result<Vec<u8>, SyncError> {
        let url = self
            .base
            .join(relative)
            .map_err(|e| SyncError::Inconsistent {
                id: self.id.clone(),
                detail: format!("cannot join `{relative}`: {e}"),
            })?;
        let response = self.fetcher.get(&url, None).await?;
        if response.body.len() as u64 > self.max_body_bytes {
            return Err(SyncError::Refused {
                id: self.id.clone(),
                detail: format!(
                    "`{relative}` is {} bytes, above the {} byte limit",
                    response.body.len(),
                    self.max_body_bytes
                ),
            });
        }
        // Cache bodies so a re-run of a failed sync does not re-download the whole repository.
        self.cache
            .put(url.as_str(), &response.body, &(None, None))?;
        Ok(response.body)
    }
}

async fn fetch_descriptor(reader: &BodyReader, id: &str) -> Result<RepositoryIndex, SyncError> {
    let bytes = reader.read("repository.json").await?;
    let text = std::str::from_utf8(&bytes).map_err(|_| SyncError::Inconsistent {
        id: id.to_string(),
        detail: "repository.json is not UTF-8".into(),
    })?;
    let descriptor = RepositoryIndex::parse(text)?;
    if descriptor.id != id {
        return Err(SyncError::Inconsistent {
            id: id.to_string(),
            detail: format!(
                "the descriptor at the configured URL belongs to `{}`",
                descriptor.id
            ),
        });
    }
    Ok(descriptor)
}

async fn stage_copy(
    store: &Store,
    id: &str,
    reader: &BodyReader,
    descriptor: &RepositoryIndex,
    metadata: &VerifiedMetadata,
    record: &RepositoryRecord,
) -> Result<PathBuf, SyncError> {
    let staging = store.stage(id)?;
    let result = stage_into(&staging, reader, descriptor, metadata).await;
    match result {
        Ok(stats) => {
            let record = SyncRecord {
                format: crate::store::RECORD_FORMAT,
                repository: id.to_string(),
                url: record.url.clone(),
                descriptor_id: descriptor.id.clone(),
                synced_at: Utc::now(),
                expires: metadata.expires(),
                versions: metadata.verified.versions.clone(),
                root_fingerprint: root_fingerprint(metadata.root()),
                channels: descriptor.channels.clone(),
                files: stats.0,
                bytes: stats.1,
            };
            let bytes = serde_json::to_vec_pretty(&record).map_err(|e| SyncError::Record {
                path: staging.join(RECORD_NAME),
                detail: e.to_string(),
            })?;
            write_file(&staging.join(RECORD_NAME), &bytes)?;
            Ok(staging)
        }
        Err(error) => {
            // Nothing was swapped: the live copy is the previous one.
            store.discard_staged(id)?;
            Err(error)
        }
    }
}

async fn stage_into(
    staging: &Path,
    reader: &BodyReader,
    descriptor: &RepositoryIndex,
    metadata: &VerifiedMetadata,
) -> Result<(usize, u64), SyncError> {
    let mut files = 0_usize;
    let mut bytes = 0_u64;

    let descriptor_body = reader.read("repository.json").await?;
    write_file(&staging.join("repository.json"), &descriptor_body)?;
    files += 1;
    bytes += descriptor_body.len() as u64;

    let metadata_dir = staging.join("metadata");
    // The root document is fetched and verified once, above; the payload that was accepted is what
    // gets written, so the copy's root of trust is exactly the one this sync chained from.
    let root_body = serde_json::to_vec(&metadata.verified.root).map_err(|e| SyncError::Record {
        path: metadata_dir.join("root.json"),
        detail: e.to_string(),
    })?;
    write_file(&metadata_dir.join("root.json"), &root_body)?;
    files += 1;
    bytes += root_body.len() as u64;
    for (name, body) in &metadata.documents {
        write_file(&metadata_dir.join(name), body)?;
        files += 1;
        bytes += body.len() as u64;
    }

    for channel in &descriptor.channels {
        let relative = format!("{}/index.json", channel.as_str());
        let promised = metadata
            .verified
            .targets
            .targets
            .get(&relative)
            .ok_or_else(|| SyncError::Inconsistent {
                id: descriptor.id.clone(),
                detail: format!("signed targets does not list `{relative}`"),
            })?;
        let body = reader.read(&relative).await?;
        check_digest(&descriptor.id, &relative, promised, &body)?;
        write_file(&staging.join(&relative), &body)?;
        files += 1;
        bytes += body.len() as u64;

        // Every manifest the index names is a target; copy the ones this repository serves and
        // check each against the signed digest. A manifest in the index but absent from targets is
        // a repository bug, and copying it unverified would defeat the point of syncing.
        let index =
            nexa_repository::ChannelIndex::parse(std::str::from_utf8(&body).map_err(|_| {
                SyncError::Inconsistent {
                    id: descriptor.id.clone(),
                    detail: format!("`{relative}` is not UTF-8"),
                }
            })?)?;
        for entry in &index.packages {
            let promised = metadata
                .verified
                .targets
                .targets
                .get(&entry.manifest_path)
                .ok_or_else(|| SyncError::Inconsistent {
                    id: descriptor.id.clone(),
                    detail: format!(
                        "`{}` is in the channel index but not in the signed targets",
                        entry.manifest_path
                    ),
                })?;
            let body = reader.read(&entry.manifest_path).await?;
            check_digest(&descriptor.id, &entry.manifest_path, promised, &body)?;
            let manifest_digest = Digest::sha256(&body).to_string();
            if manifest_digest != entry.manifest_sha256 {
                return Err(SyncError::Inconsistent {
                    id: descriptor.id.clone(),
                    detail: format!(
                        "`{}` does not match the digest its index entry records",
                        entry.manifest_path
                    ),
                });
            }
            write_file(&staging.join(&entry.manifest_path), &body)?;
            files += 1;
            bytes += body.len() as u64;
        }
    }
    Ok((files, bytes))
}

fn check_digest(
    id: &str,
    relative: &str,
    promised: &nexa_security::tuf::TargetEntry,
    body: &[u8],
) -> Result<(), SyncError> {
    if promised.length != body.len() as u64 {
        return Err(SyncError::Inconsistent {
            id: id.to_string(),
            detail: format!(
                "`{relative}` is {} bytes, signed targets says {}",
                body.len(),
                promised.length
            ),
        });
    }
    let expected = Digest::parse(&promised.sha256)?;
    expected
        .verify(&Digest::sha256(body))
        .map_err(|_| SyncError::Inconsistent {
            id: id.to_string(),
            detail: format!("`{relative}` does not match the digest in the signed targets"),
        })
}

/// Read the root of trust recorded in a local copy.
///
/// The copy stores the root *payload*, without its envelope: the envelope's signatures were checked
/// when the copy was written, and re-checking them here would only re-check what this client
/// already accepted. What the next sync needs is the payload, because that is what a new root has
/// to be signed against.
fn read_root(directory: &Path) -> Result<RootPayload, SyncError> {
    let path = directory.join("metadata/root.json");
    let bytes = std::fs::read(&path).map_err(SyncError::io(&path))?;
    serde_json::from_slice(&bytes).map_err(|e| SyncError::Record {
        path,
        detail: format!("the stored root of trust does not parse: {e}"),
    })
}

fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8], role: &str) -> Result<T, SyncError> {
    serde_json::from_slice(bytes).map_err(|e| SyncError::Inconsistent {
        id: String::from("<metadata>"),
        detail: format!("metadata/{role}.json does not parse: {e}"),
    })
}

fn outcome_of(
    copy: &VerifiedCopy,
    changed: bool,
    root_rotated: bool,
    up_to_date: bool,
) -> SyncOutcome {
    let record = copy.record();
    SyncOutcome {
        id: record.repository.clone(),
        changed,
        root_rotated,
        root_fingerprint: record.root_fingerprint.clone(),
        synced_at: record.synced_at,
        expires: record.expires,
        versions: record.versions.clone(),
        channels: record.channels.clone(),
        files: record.files,
        bytes: record.bytes,
        up_to_date,
        trust: nexa_state::RepositoryTrust {
            trusted_root: None,
            versions: None,
            metadata_fetched_at: Some(record.synced_at),
            root_fingerprints: Vec::new(),
            trust_on_first_use: false,
        },
    }
}
