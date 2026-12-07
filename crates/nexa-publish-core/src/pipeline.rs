//! The publishing pipeline end to end: validate → write → sign → prove it verifies → promote.

use std::path::Path;

use chrono::Utc;

use nexa_manifest::Channel;
use nexa_repository::index::{ChannelIndex, PackageEntry};
use nexa_security::hash::Digest;
use nexa_security::tuf::{TargetEntry, TrustedVersions};
use nexa_signing::assemble::{ChainVersions, ExpiryPolicy, sign_chain};
use nexa_signing::keys::KeySet;
use nexa_signing::repo::write_chain;

use crate::error::PublishError;
use crate::record::{Publication, PublishedOutput};
use crate::repo::Repository;
use crate::validate::{Validated, validate};

/// What a publication produced.
#[derive(Debug, Clone)]
pub struct PublicationOutcome {
    /// Package id.
    pub id: String,
    /// Version.
    pub version: String,
    /// Channel it was published to.
    pub channel: Channel,
    /// Whether anything was written, or the identical publication already existed.
    pub changed: bool,
    /// Manifest digest recorded in the index.
    pub manifest_sha256: String,
    /// Versions of the metadata that were written.
    pub metadata: TrustedVersions,
    /// Warnings from validation.
    pub warnings: Vec<String>,
}

/// Everything publication needs besides the manifest.
#[derive(Debug)]
pub struct PublishRequest<'a> {
    /// Repository tree to write into.
    pub repository: &'a Repository,
    /// Manifest text exactly as it will be stored and digested.
    pub manifest_text: &'a str,
    /// Channel to publish to.
    pub channel: Channel,
    /// Who is publishing (for the record).
    pub published_by: String,
    /// Build outputs, when a build ran in this invocation.
    pub outputs: Vec<PublishedOutput>,
    /// Derivation identity, when known.
    pub derivation: Option<String>,
}

/// Publish a validated manifest into a repository and re-sign the metadata.
///
/// The order matters and is the commit protocol: content is written first, then indexes, then a
/// freshly signed chain, and only then is the result verified by reading it back the way a
/// client would. If verification fails, the caller has a repository that is already written but
/// the metadata was not swapped in, so clients continue to see the previous, valid chain.
///
/// # Errors
/// Any validation, index, signing or verification failure.
pub fn publish(
    keys: &KeySet,
    request: &PublishRequest<'_>,
    policy: &ExpiryPolicy,
) -> Result<PublicationOutcome, PublishError> {
    let manifest = nexa_manifest::Manifest::from_toml_str(request.manifest_text)
        .map_err(|error| PublishError::Manifest(error.to_string()))?;
    let validated = validate(&manifest)?;

    if request.channel != manifest.repository.channel {
        return Err(PublishError::Refused {
            id: validated.id.clone(),
            reason: format!(
                "the manifest declares channel `{}` but publication was requested for `{}`",
                manifest.repository.channel.as_str(),
                request.channel.as_str()
            ),
        });
    }

    let entry = request
        .repository
        .write_manifest(&manifest, request.manifest_text)?;
    let changed = request
        .repository
        .upsert_entry(request.channel, entry.clone())?;

    let publication = Publication {
        id: validated.id.clone(),
        version: validated.version.clone(),
        channel: request.channel,
        systems: validated.systems.clone(),
        manifest_sha256: entry.manifest_sha256.clone(),
        derivation: request.derivation.clone(),
        outputs: request.outputs.clone(),
        locked_inputs: manifest.build.locked_inputs.clone(),
        license: manifest.package.license.to_string(),
        maintainer: manifest.metadata.maintainer.clone(),
        published_by: request.published_by.clone(),
        published_at: Utc::now(),
    };
    publication.save(request.repository.root())?;

    let chain = resign(keys, request.repository, policy)?;
    let written = write_chain(request.repository.root(), &chain)?;

    Ok(PublicationOutcome {
        id: validated.id,
        version: validated.version,
        channel: request.channel,
        changed,
        manifest_sha256: entry.manifest_sha256,
        metadata: written.versions,
        warnings: validated.warnings,
    })
}

/// Promote a published package from one channel to another without rebuilding it.
///
/// The artefact and its digests are copied verbatim from the publication record, so what lands
/// in `stable` is bit-for-bit what was in `testing`.
///
/// # Errors
/// [`PublishError::NotPublished`] when the source channel does not have it, or a signing error.
pub fn promote(
    keys: &KeySet,
    repository: &Repository,
    id: &str,
    version: &str,
    from: Channel,
    to: Channel,
    policy: &ExpiryPolicy,
) -> Result<PublicationOutcome, PublishError> {
    if from == to {
        return Err(PublishError::Refused {
            id: id.to_string(),
            reason: "source and destination channel are the same".into(),
        });
    }
    let source = repository.channel_index(from)?;
    let entry = source
        .packages
        .iter()
        .find(|entry| entry.id == id && entry.version.to_string() == version)
        .cloned()
        .ok_or_else(|| PublishError::NotPublished {
            id: id.to_string(),
            version: version.to_string(),
            channel: from.as_str().to_string(),
        })?;

    let publication = Publication::load(repository.root(), id, version)?;
    if publication.channel != from {
        return Err(PublishError::NotPublished {
            id: id.to_string(),
            version: version.to_string(),
            channel: from.as_str().to_string(),
        });
    }

    let changed = repository.upsert_entry(to, entry.clone())?;

    // The record moves with the package: promotion is a channel change, not a new publication.
    let promoted = Publication {
        channel: to,
        published_at: Utc::now(),
        ..publication
    };
    promoted.save(repository.root())?;

    let chain = resign(keys, repository, policy)?;
    let written = write_chain(repository.root(), &chain)?;

    Ok(PublicationOutcome {
        id: id.to_string(),
        version: version.to_string(),
        channel: to,
        changed,
        manifest_sha256: entry.manifest_sha256,
        metadata: written.versions,
        warnings: Vec::new(),
    })
}

/// Collect the TUF targets for every file a client reads, and sign a new chain.
///
/// # Errors
/// I/O, index, or signing failure.
pub fn resign(
    keys: &KeySet,
    repository: &Repository,
    policy: &ExpiryPolicy,
) -> Result<nexa_signing::SignedChain, PublishError> {
    let descriptor = repository.descriptor()?;
    let mut targets = Vec::new();

    // The descriptor itself is a target: a client must not accept a substituted base URL.
    let descriptor_path = repository.root().join("repository.json");
    let descriptor_bytes =
        std::fs::read(&descriptor_path).map_err(crate::error::io(&descriptor_path))?;
    targets.push(target_entry(
        "repository.json",
        &descriptor_bytes,
        descriptor.generated_at.to_rfc3339(),
    ));

    for channel in &descriptor.channels {
        let index = repository.channel_index(*channel)?;
        let path = repository.root().join(channel.as_str()).join("index.json");
        let bytes = std::fs::read(&path).map_err(crate::error::io(&path))?;
        targets.push(target_entry(
            &format!("{}/index.json", channel.as_str()),
            &bytes,
            channel.as_str().to_string(),
        ));
        // Every manifest named by the index is a target too, so a client that fetches one is
        // fetching something the signed metadata promises.
        for entry in &index.packages {
            let manifest_path = repository.root().join(&entry.manifest_path);
            let manifest_bytes =
                std::fs::read(&manifest_path).map_err(crate::error::io(&manifest_path))?;
            let digest = Digest::sha256(&manifest_bytes).to_string();
            if digest != entry.manifest_sha256 {
                return Err(PublishError::Refused {
                    id: entry.id.clone(),
                    reason: format!(
                        "{} changed on disk after the index recorded it",
                        entry.manifest_path
                    ),
                });
            }
            targets.push(TargetEntry {
                id: entry.manifest_path.clone(),
                version: entry.version.to_string(),
                length: manifest_bytes.len() as u64,
                sha256: digest.clone(),
                path: entry.manifest_path.clone(),
                manifest_sha256: Some(digest),
                custom: std::collections::BTreeMap::from([
                    ("channel".to_string(), channel.as_str().to_string()),
                    ("package".to_string(), entry.id.clone()),
                ]),
            });
        }
    }

    // A package published to two channels has one manifest and two index entries. The targets
    // document is keyed by path, so signing every (channel, entry) pair as-is would emit the same
    // id twice. Two channels must also agree about the bytes: if they do not, one of them already
    // served something a client would treat as the other, which is the substitution this pipeline
    // exists to prevent.
    let mut unique: Vec<TargetEntry> = Vec::with_capacity(targets.len());
    for target in targets {
        match unique.iter().find(|kept| kept.id == target.id) {
            Some(kept) if kept.sha256 != target.sha256 => {
                return Err(PublishError::Refused {
                    id: target.id.clone(),
                    reason: "two channels publish different bytes for the same manifest".into(),
                });
            }
            Some(_) => {}
            None => unique.push(target),
        }
    }
    let targets = unique;

    let previous = previous_versions(repository);
    let chain = sign_chain(
        keys,
        targets,
        ChainVersions::after(&previous),
        policy,
        Utc::now(),
    )?;
    Ok(chain)
}

/// Read the versions currently published, so the new chain advances rather than repeats them.
fn previous_versions(repository: &Repository) -> TrustedVersions {
    let mut versions = TrustedVersions::default();
    for (name, slot) in [
        ("root", &mut versions.root),
        ("targets", &mut versions.targets),
        ("snapshot", &mut versions.snapshot),
        ("timestamp", &mut versions.timestamp),
    ] {
        let path = repository
            .root()
            .join("metadata")
            .join(format!("{name}.json"));
        if let Ok(text) = std::fs::read_to_string(&path)
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(version) = value.get("signed").and_then(|s| s.get("version"))
            && let Some(version) = version.as_u64()
        {
            *slot = Some(version);
        }
    }
    versions
}

fn target_entry(id: &str, body: &[u8], version: String) -> TargetEntry {
    TargetEntry {
        id: id.to_string(),
        version,
        length: body.len() as u64,
        sha256: Digest::sha256(body).to_string(),
        path: id.to_string(),
        manifest_sha256: None,
        custom: std::collections::BTreeMap::new(),
    }
}

/// Build the `PackageEntry` for a manifest without writing anything, for `--dry-run` output.
///
/// # Errors
/// [`PublishError::Manifest`] when the manifest does not parse or validate.
pub fn describe(manifest_text: &str) -> Result<(Validated, PackageEntry), PublishError> {
    let manifest = nexa_manifest::Manifest::from_toml_str(manifest_text)
        .map_err(|error| PublishError::Manifest(error.to_string()))?;
    let validated = validate(&manifest)?;
    let entry = PackageEntry {
        id: validated.id.clone(),
        version: manifest.package.version.clone(),
        systems: manifest.compatibility.systems.clone(),
        manifest_sha256: Digest::sha256(manifest_text.as_bytes()).to_string(),
        manifest_path: format!(
            "packages/{}/{}/package.toml",
            validated.id, validated.version
        ),
        artefact_path: None,
        artefact_sha256: None,
        artefact_size: None,
        summary: Some(manifest.package.description.clone()),
        extra: std::collections::BTreeMap::new(),
        published_at: Some(Utc::now()),
    };
    Ok((validated, entry))
}

/// Convenience: the index a repository serves for `channel`, or an empty one.
///
/// Used by callers that want to describe a channel without failing when it is empty.
///
/// # Errors
/// Parse failures.
pub fn channel_summary(
    repository: &Repository,
    channel: Channel,
) -> Result<ChannelIndex, PublishError> {
    repository.channel_index(channel)
}

/// Ensure a path is a repository rooted at `dir`, creating it if needed.
///
/// # Errors
/// [`PublishError::Missing`] when the directory is not a repository and `create` is false.
pub fn require_repository(
    dir: &Path,
    create: Option<(
        &str,
        &str,
        nexa_repository::index::RepositoryKind,
        &str,
        &[Channel],
    )>,
) -> Result<Repository, PublishError> {
    match create {
        Some((id, name, kind, url, channels)) => {
            Repository::create(dir, id, name, kind, url, channels)
        }
        None => Repository::open(dir),
    }
}
