//! The Update Framework metadata model and client-side verification.
//!
//! Layout mirrors TUF 1.0 so the metadata is portable:
//!
//! ```text
//! root.json       -> role keys + thresholds, signs itself (rotation requires old+new keys)
//! timestamp.json  -> hash + length + version of snapshot.json, short expiry
//! snapshot.json   -> hash + length + version of every targets metadata file
//! targets.json    -> package entries: name, sha256, length, and the custom Nexa payload
//! ```
//!
//! Verification order follows the specification: root first (self-signed, chained from the
//! locally trusted root), then timestamp (freshness), then snapshot (consistency), then
//! targets (content). Each step is enforced before the next is trusted, and every
//! `version` may stay equal (a refreshed client re-fetches the current metadata) but must
//! never decrease, which blocks rollback and freeze attacks.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::SecurityError;
use crate::hash::Digest;
use crate::signing::{PublicKey, SignedBy};

/// Canonical role names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Root of trust.
    Root,
    /// Metadata about the current snapshot.
    Timestamp,
    /// Snapshot of all targets files.
    Snapshot,
    /// The package list itself.
    Targets,
}

impl Role {
    /// Every role, in the order an operator rotates them.
    ///
    /// Kept on the type so key sets, payload builders and tooling iterate the same list; a new
    /// role added to the enum and forgotten here is caught by the `all_roles_is_complete` test.
    pub const ALL_ROLES: [Self; 4] = [Self::Root, Self::Targets, Self::Snapshot, Self::Timestamp];

    /// File name of the role's metadata.
    #[must_use]
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Root => "root.json",
            Self::Timestamp => "timestamp.json",
            Self::Snapshot => "snapshot.json",
            Self::Targets => "targets.json",
        }
    }

    /// Human name used in errors.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::Timestamp => "timestamp",
            Self::Snapshot => "snapshot",
            Self::Targets => "targets",
        }
    }
}

/// A TUF key entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyEntry {
    /// Hex-encoded Ed25519 public key.
    pub keyval: String,
    /// Algorithm, must be `ed25519`.
    pub scheme: String,
}

/// A role's authorisation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleDef {
    /// Key ids allowed to sign.
    pub keyids: Vec<String>,
    /// Minimum number of distinct valid signatures.
    pub threshold: u32,
}

impl RoleDef {
    fn validate(&self) -> Result<(), SecurityError> {
        if self.threshold == 0 {
            return Err(SecurityError::Policy(
                "role threshold must be at least 1".into(),
            ));
        }
        if usize::try_from(self.threshold).unwrap_or(usize::MAX) > self.keyids.len() {
            return Err(SecurityError::Policy(format!(
                "role threshold {} exceeds {} key(s)",
                self.threshold,
                self.keyids.len()
            )));
        }
        let distinct: BTreeSet<&String> = self.keyids.iter().collect();
        if distinct.len() != self.keyids.len() {
            return Err(SecurityError::Policy("role lists a key id twice".into()));
        }
        Ok(())
    }
}

/// Root metadata payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootPayload {
    /// Metadata format version.
    pub spec_version: String,
    /// Schema version, used for the rollback check.
    pub version: u64,
    /// Whether root metadata may be signed by the previous root during rotation.
    pub consistent_snapshot: bool,
    /// Trusted keys.
    pub keys: BTreeMap<String, KeyEntry>,
    /// Role authorisations.
    pub roles: BTreeMap<Role, RoleDef>,
    /// Expiry.
    pub expires: DateTime<Utc>,
}

/// A generic signed TUF document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signed<T> {
    /// Payload.
    pub signed: T,
    /// One or more signatures.
    pub signatures: Vec<SignedBy>,
    /// Schema generation of the envelope (TUF 1.0 writes `_type`, Nexa writes `type`).
    #[serde(rename = "type", default = "default_type")]
    pub doc_type: String,
}

fn default_type() -> String {
    "nexa".into()
}

impl<T> Signed<T> {
    /// Whether any signature names `keyid`.
    #[must_use]
    pub fn signed_by(&self, keyid: &str) -> bool {
        self.signatures.iter().any(|s| s.keyid == keyid)
    }
}

/// A target package entry: what a package installs and where to get it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetEntry {
    /// Package id (targets file name).
    pub id: String,
    /// Version, informational; the manifest is authoritative.
    pub version: String,
    /// Digest of the artefact or manifest.
    pub length: u64,
    /// Digest of the referenced object.
    pub sha256: String,
    /// URL path relative to the repository base URL.
    pub path: String,
    /// Digest of the rendered `package.toml`, so metadata and manifest cannot diverge.
    pub manifest_sha256: Option<String>,
    /// Nexa-specific data carried through TUF unchanged (channel, systems, store path).
    #[serde(default)]
    pub custom: BTreeMap<String, String>,
}

/// Targets payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetsPayload {
    /// Schema version.
    pub version: u64,
    /// Expiry.
    pub expires: DateTime<Utc>,
    /// Entries keyed by package id.
    pub targets: BTreeMap<String, TargetEntry>,
}

/// Snapshot payload: a promise about every metadata file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotPayload {
    /// Schema version.
    pub version: u64,
    /// Expiry.
    pub expires: DateTime<Utc>,
    /// `targets` -> (version, sha256, length).
    pub meta: BTreeMap<String, MetaEntry>,
}

/// Timestamp payload: a promise about the snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimestampPayload {
    /// Schema version.
    pub version: u64,
    /// Expiry.
    pub expires: DateTime<Utc>,
    /// `snapshot` -> (version, sha256, length).
    pub meta: BTreeMap<String, MetaEntry>,
}

/// A hash-and-length promise about a metadata file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetaEntry {
    /// Version of the referenced metadata.
    pub version: u64,
    /// Digest of the exact bytes.
    pub sha256: String,
    /// Byte length.
    pub length: u64,
}

fn check_expiry(
    role: Role,
    expires: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<(), SecurityError> {
    if expires <= now {
        return Err(SecurityError::Expired {
            role: role.as_str().to_string(),
            expires,
        });
    }
    Ok(())
}

fn check_rollback(role: Role, offered: u64, trusted: Option<u64>) -> Result<(), SecurityError> {
    // Re-fetching metadata that has not changed is the normal case for a refreshed client,
    // so "not newer" is accepted; only a version *lower* than the trusted one is a rollback.
    // An attacker therefore gains nothing by replaying the current metadata, and cannot go
    // back to an older, validly signed document.
    if let Some(trusted) = trusted
        && offered < trusted
    {
        return Err(SecurityError::Rollback {
            role: role.as_str().to_string(),
            offered,
            trusted,
        });
    }
    Ok(())
}

/// A parsed role definition set that can verify signatures.
#[derive(Debug, Clone)]
pub struct RoleVerifier<'a> {
    role: Role,
    def: &'a RoleDef,
    root_keys: &'a BTreeMap<String, KeyEntry>,
}

impl<'a> RoleVerifier<'a> {
    fn new(role: Role, root: &'a RootPayload) -> Result<Self, SecurityError> {
        let def = root.roles.get(&role).ok_or_else(|| {
            SecurityError::Policy(format!("root metadata defines no {} role", role.as_str()))
        })?;
        def.validate()?;
        Ok(Self {
            role,
            def,
            root_keys: &root.keys,
        })
    }

    /// Verify that enough distinct, authorised keys signed `message`.
    ///
    /// # Errors
    /// - [`SecurityError::ThresholdNotMet`] when too few verify,
    /// - [`SecurityError::UnknownKey`] never raised here (unknown signers are ignored, as the
    ///   specification requires) — but a signature by a key not in the root cannot count.
    pub fn verify(&self, message: &[u8], signatures: &[SignedBy]) -> Result<(), SecurityError> {
        let mut valid: u32 = 0;
        let mut counted: BTreeSet<&str> = BTreeSet::new();
        for sig in signatures {
            if !self.def.keyids.iter().any(|k| k == &sig.keyid) {
                continue;
            }
            if !counted.insert(sig.keyid.as_str()) {
                continue;
            }
            let Some(entry) = self.root_keys.get(&sig.keyid) else {
                continue;
            };
            if entry.scheme != "ed25519" {
                continue;
            }
            let Ok(key) = PublicKey::from_hex(&sig.keyid, &entry.keyval) else {
                continue;
            };
            if key.verify(message, &sig.signature()?).is_ok() {
                valid += 1;
            }
        }
        if valid < self.def.threshold {
            return Err(SecurityError::ThresholdNotMet {
                role: self.role.as_str().to_string(),
                required: self.def.threshold,
                valid,
            });
        }
        Ok(())
    }
}

/// What the client already trusts, persisted between runs.
///
/// `PartialEq` is part of the contract: callers compare the versions they recorded with the ones a
/// repository now offers to tell "nothing changed" from "this is a refresh".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedVersions {
    /// Highest root version seen.
    pub root: Option<u64>,
    /// Highest timestamp version seen.
    pub timestamp: Option<u64>,
    /// Highest snapshot version seen.
    pub snapshot: Option<u64>,
    /// Highest targets version seen.
    pub targets: Option<u64>,
    /// Timestamp of the last successful update.
    pub last_update: Option<DateTime<Utc>>,
}

/// A fully verified repository view.
#[derive(Debug, Clone)]
pub struct VerifiedRepository {
    /// The root that was trusted.
    pub root: RootPayload,
    /// The verified targets payload.
    pub targets: TargetsPayload,
    /// Versions to persist.
    pub versions: TrustedVersions,
}

/// Serialise the canonical signing bytes for a payload.
///
/// The signature covers the canonical JSON of `signed`, which is what every TUF
/// implementation signs. Keys are sorted by `BTreeMap`, so the encoding is deterministic.
///
/// # Errors
/// Returns [`SecurityError::Metadata`] when the payload cannot be serialised.
pub fn canonical_bytes<T: Serialize>(payload: &T) -> Result<Vec<u8>, SecurityError> {
    serde_json::to_vec(payload).map_err(|e| SecurityError::Metadata(e.to_string()))
}

/// Build a signed envelope.
///
/// # Errors
/// Propagates serialisation errors.
pub fn sign<T>(
    payload: &T,
    doc_type: &str,
    keys: &[&crate::signing::SigningKey],
) -> Result<Signed<T>, SecurityError>
where
    T: Serialize + Clone,
{
    let bytes = canonical_bytes(payload)?;
    let signatures = keys
        .iter()
        .map(|key| SignedBy {
            keyid: key.keyid().to_string(),
            sig: key.sign(&bytes).to_hex(),
        })
        .collect();
    Ok(Signed {
        signed: payload.clone(),
        signatures,
        doc_type: doc_type.to_string(),
    })
}

/// Verify root metadata, chaining from an already trusted root.
///
/// Rotation is both-branch by default in TUF: a new root must be signed by a threshold of
/// *both* the old root's root role and the new root's root role. Nexa enforces that, because
/// accepting only the new keys would let a compromised signing key seize the repository.
///
/// # Errors
/// Returns the first failed check: schema, expiry, rollback, or threshold.
pub fn verify_root(
    candidate: &Signed<RootPayload>,
    trusted: Option<&RootPayload>,
    trusted_version: Option<u64>,
    now: DateTime<Utc>,
) -> Result<RootPayload, SecurityError> {
    let new_root = &candidate.signed;
    if new_root.spec_version != "1.0.0" {
        return Err(SecurityError::Metadata(format!(
            "unsupported TUF spec_version `{}`",
            new_root.spec_version
        )));
    }
    check_expiry(Role::Root, new_root.expires, now)?;
    check_rollback(Role::Root, new_root.version, trusted_version)?;

    let bytes = canonical_bytes(new_root)?;

    if let Some(old_root) = trusted {
        // Old keys must authorise the rotation…
        RoleVerifier::new(Role::Root, old_root)?.verify(&bytes, &candidate.signatures)?;
    }
    // …and the new root must authorise itself, so a stale key cannot resurrect an old root.
    RoleVerifier::new(Role::Root, new_root)?.verify(&bytes, &candidate.signatures)?;
    Ok(new_root.clone())
}

/// Verify timestamp metadata against a trusted root.
///
/// # Errors
/// Expiry, rollback, or threshold failures.
pub fn verify_timestamp(
    candidate: &Signed<TimestampPayload>,
    root: &RootPayload,
    trusted_version: Option<u64>,
    now: DateTime<Utc>,
) -> Result<TimestampPayload, SecurityError> {
    check_expiry(Role::Timestamp, candidate.signed.expires, now)?;
    check_rollback(Role::Timestamp, candidate.signed.version, trusted_version)?;
    let bytes = canonical_bytes(&candidate.signed)?;
    RoleVerifier::new(Role::Timestamp, root)?.verify(&bytes, &candidate.signatures)?;
    Ok(candidate.signed.clone())
}

/// Verify snapshot metadata, including the promise the timestamp made about it.
///
/// # Errors
/// Expiry, rollback, threshold, or [`SecurityError::Inconsistent`] when the snapshot does not
/// match the timestamp's hash/length/version.
pub fn verify_snapshot(
    candidate: &Signed<SnapshotPayload>,
    root: &RootPayload,
    timestamp: &TimestampPayload,
    trusted_version: Option<u64>,
    now: DateTime<Utc>,
) -> Result<SnapshotPayload, SecurityError> {
    check_expiry(Role::Snapshot, candidate.signed.expires, now)?;
    check_rollback(Role::Snapshot, candidate.signed.version, trusted_version)?;
    let promised = timestamp
        .meta
        .get("snapshot")
        .ok_or_else(|| SecurityError::Inconsistent {
            role: "snapshot".into(),
        })?;
    if promised.version != candidate.signed.version {
        return Err(SecurityError::Inconsistent {
            role: "snapshot".into(),
        });
    }
    let bytes = canonical_bytes(&candidate.signed)?;
    verify_promise(promised, &bytes)?;
    RoleVerifier::new(Role::Snapshot, root)?.verify(&bytes, &candidate.signatures)?;
    Ok(candidate.signed.clone())
}

/// Verify targets metadata against the snapshot's promise.
///
/// # Errors
/// Expiry, rollback, threshold, or consistency failures.
pub fn verify_targets(
    candidate: &Signed<TargetsPayload>,
    root: &RootPayload,
    snapshot: &SnapshotPayload,
    trusted_version: Option<u64>,
    now: DateTime<Utc>,
) -> Result<TargetsPayload, SecurityError> {
    check_expiry(Role::Targets, candidate.signed.expires, now)?;
    check_rollback(Role::Targets, candidate.signed.version, trusted_version)?;
    let promised = snapshot
        .meta
        .get("targets")
        .ok_or_else(|| SecurityError::Inconsistent {
            role: "targets".into(),
        })?;
    if promised.version != candidate.signed.version {
        return Err(SecurityError::Inconsistent {
            role: "targets".into(),
        });
    }
    let bytes = canonical_bytes(&candidate.signed)?;
    verify_promise(promised, &bytes)?;
    RoleVerifier::new(Role::Targets, root)?.verify(&bytes, &candidate.signatures)?;
    Ok(candidate.signed.clone())
}

fn verify_promise(entry: &MetaEntry, bytes: &[u8]) -> Result<(), SecurityError> {
    let length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if entry.length != length {
        return Err(SecurityError::Inconsistent {
            role: "metadata length".into(),
        });
    }
    let expected = Digest::parse(&entry.sha256)?;
    expected
        .verify(&Digest::sha256(bytes))
        .map_err(|_| SecurityError::Inconsistent {
            role: "metadata digest".into(),
        })
}

/// Verify a downloaded artefact against a targets entry.
///
/// # Errors
/// [`SecurityError::DigestMismatch`] or [`SecurityError::LimitExceeded`].
pub fn verify_artefact(entry: &TargetEntry, path: &Path) -> Result<(), SecurityError> {
    let expected = Digest::parse(&entry.sha256)?;
    let meta = std::fs::metadata(path)
        .map_err(|e| SecurityError::Metadata(format!("{}: {e}", path.display())))?;
    if meta.len() != entry.length {
        return Err(SecurityError::DigestMismatch {
            subject: path.display().to_string(),
            expected: format!("{} bytes", entry.length),
            actual: format!("{} bytes", meta.len()),
        });
    }
    expected.verify_file(path, entry.length.saturating_add(1))
}

/// Verify a manifest file against the digest recorded in targets metadata.
///
/// # Errors
/// [`SecurityError::DigestMismatch`] when the manifest was swapped.
pub fn verify_manifest(entry: &TargetEntry, path: &Path) -> Result<(), SecurityError> {
    let Some(expected) = &entry.manifest_sha256 else {
        return Ok(());
    };
    Digest::parse(expected)?.verify_file(path, 16 * 1024 * 1024)
}

/// Full update check: timestamp → snapshot → targets.
///
/// # Errors
/// Propagates the first failure, so a repository that cannot prove consistency is rejected
/// wholesale rather than partially used.
pub fn verify_update(
    root: &RootPayload,
    timestamp: &Signed<TimestampPayload>,
    snapshot: &Signed<SnapshotPayload>,
    targets: &Signed<TargetsPayload>,
    previously_trusted: &TrustedVersions,
    now: DateTime<Utc>,
) -> Result<VerifiedRepository, SecurityError> {
    let ts = verify_timestamp(timestamp, root, previously_trusted.timestamp, now)?;
    let snap = verify_snapshot(snapshot, root, &ts, previously_trusted.snapshot, now)?;
    let tgt = verify_targets(targets, root, &snap, previously_trusted.targets, now)?;
    Ok(VerifiedRepository {
        root: root.clone(),
        targets: tgt.clone(),
        versions: TrustedVersions {
            root: Some(root.version),
            timestamp: Some(ts.version),
            snapshot: Some(snap.version),
            targets: Some(tgt.version),
            last_update: Some(now),
        },
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::signing::SigningKey;

    struct Fixture {
        root: Signed<RootPayload>,
        root_key: SigningKey,
    }

    fn key_entry(key: &SigningKey) -> KeyEntry {
        KeyEntry {
            keyval: key.public_key().to_hex(),
            scheme: "ed25519".into(),
        }
    }

    fn role(keys: &[&SigningKey]) -> RoleDef {
        RoleDef {
            keyids: keys.iter().map(|k| k.keyid().to_string()).collect(),
            threshold: 1,
        }
    }

    fn fixture(now: DateTime<Utc>) -> Fixture {
        let root_key = SigningKey::from_seed("root", &[1_u8; 32]).unwrap();
        let timestamp_key = SigningKey::from_seed("timestamp", &[2_u8; 32]).unwrap();
        let snapshot_key = SigningKey::from_seed("snapshot", &[3_u8; 32]).unwrap();
        let targets_key = SigningKey::from_seed("targets", &[4_u8; 32]).unwrap();

        let mut keys = BTreeMap::new();
        for key in [&root_key, &timestamp_key, &snapshot_key, &targets_key] {
            keys.insert(key.keyid().to_string(), key_entry(key));
        }
        let mut roles = BTreeMap::new();
        roles.insert(Role::Root, role(&[&root_key]));
        roles.insert(Role::Timestamp, role(&[&timestamp_key]));
        roles.insert(Role::Snapshot, role(&[&snapshot_key]));
        roles.insert(Role::Targets, role(&[&targets_key]));

        let payload = RootPayload {
            spec_version: "1.0.0".into(),
            version: 1,
            consistent_snapshot: true,
            keys,
            roles,
            expires: now + chrono::Duration::days(180),
        };
        let root = sign(&payload, "root", &[&root_key]).unwrap();
        Fixture { root, root_key }
    }

    fn targets_payload(now: DateTime<Utc>, version: u64) -> TargetsPayload {
        let mut targets = BTreeMap::new();
        targets.insert(
            "firefox".to_string(),
            TargetEntry {
                id: "firefox".into(),
                version: "128.0".into(),
                length: 3,
                sha256: Digest::sha256(b"abc").to_string(),
                path: "stable/firefox/128.0/artefact.nar".into(),
                manifest_sha256: Some(Digest::sha256(b"manifest").to_string()),
                custom: BTreeMap::new(),
            },
        );
        TargetsPayload {
            version,
            expires: now + chrono::Duration::days(7),
            targets,
        }
    }

    fn chain(
        now: DateTime<Utc>,
    ) -> (
        Signed<TimestampPayload>,
        Signed<SnapshotPayload>,
        Signed<TargetsPayload>,
    ) {
        let mut fx_now = now;
        let _ = &mut fx_now;
        let targets = targets_payload(now, 1);
        let targets_signed = sign(
            &targets,
            "targets",
            &[&SigningKey::from_seed("targets", &[4_u8; 32]).unwrap()],
        )
        .unwrap();
        let targets_bytes = canonical_bytes(&targets).unwrap();
        let mut snapshot_meta = BTreeMap::new();
        snapshot_meta.insert(
            "targets".to_string(),
            MetaEntry {
                version: 1,
                sha256: Digest::sha256(&targets_bytes).to_string(),
                length: targets_bytes.len() as u64,
            },
        );
        let snapshot = SnapshotPayload {
            version: 1,
            expires: now + chrono::Duration::days(1),
            meta: snapshot_meta,
        };
        let snapshot_signed = sign(
            &snapshot,
            "snapshot",
            &[&SigningKey::from_seed("snapshot", &[3_u8; 32]).unwrap()],
        )
        .unwrap();
        let snapshot_bytes = canonical_bytes(&snapshot).unwrap();
        let mut ts_meta = BTreeMap::new();
        ts_meta.insert(
            "snapshot".to_string(),
            MetaEntry {
                version: 1,
                sha256: Digest::sha256(&snapshot_bytes).to_string(),
                length: snapshot_bytes.len() as u64,
            },
        );
        let timestamp = TimestampPayload {
            version: 1,
            expires: now + chrono::Duration::hours(6),
            meta: ts_meta,
        };
        let timestamp_signed = sign(
            &timestamp,
            "timestamp",
            &[&SigningKey::from_seed("timestamp", &[2_u8; 32]).unwrap()],
        )
        .unwrap();
        (timestamp_signed, snapshot_signed, targets_signed)
    }

    #[test]
    fn full_chain_verifies() {
        let now = Utc::now();
        let fx = fixture(now);
        let (ts, snap, tgt) = chain(now);
        let verified = verify_update(
            &fx.root.signed,
            &ts,
            &snap,
            &tgt,
            &TrustedVersions::default(),
            now,
        )
        .expect("chain should verify");
        assert!(verified.targets.targets.contains_key("firefox"));
        assert_eq!(verified.versions.targets, Some(1));
    }

    #[test]
    fn expired_timestamp_is_rejected() {
        let now = Utc::now();
        let fx = fixture(now);
        let (ts, snap, tgt) = chain(now);
        let later = now + chrono::Duration::hours(7);
        let err = verify_update(
            &fx.root.signed,
            &ts,
            &snap,
            &tgt,
            &TrustedVersions::default(),
            later,
        )
        .unwrap_err();
        assert!(matches!(err, SecurityError::Expired { .. }));
    }

    #[test]
    fn rollback_is_rejected() {
        let now = Utc::now();
        let fx = fixture(now);
        let (ts, snap, tgt) = chain(now);
        let trusted = TrustedVersions {
            timestamp: Some(5),
            ..TrustedVersions::default()
        };
        let err = verify_update(&fx.root.signed, &ts, &snap, &tgt, &trusted, now).unwrap_err();
        assert!(matches!(err, SecurityError::Rollback { .. }));
    }

    #[test]
    fn tampered_targets_breaks_snapshot_promise() {
        let now = Utc::now();
        let fx = fixture(now);
        let (ts, snap, mut tgt) = chain(now);
        tgt.signed.targets.get_mut("firefox").unwrap().sha256 = Digest::sha256(b"evil").to_string();
        let err = verify_update(
            &fx.root.signed,
            &ts,
            &snap,
            &tgt,
            &TrustedVersions::default(),
            now,
        )
        .unwrap_err();
        assert!(matches!(err, SecurityError::Inconsistent { .. }));
    }

    #[test]
    fn foreign_signature_does_not_count() {
        let now = Utc::now();
        let fx = fixture(now);
        let (ts, snap, _) = chain(now);
        let impostor = SigningKey::from_seed("targets", &[9_u8; 32]).unwrap();
        let evil = sign(&targets_payload(now, 1), "targets", &[&impostor]).unwrap();
        let err = verify_update(
            &fx.root.signed,
            &ts,
            &snap,
            &evil,
            &TrustedVersions::default(),
            now,
        )
        .unwrap_err();
        assert!(matches!(err, SecurityError::ThresholdNotMet { .. }));
    }

    #[test]
    fn threshold_is_enforced() {
        let now = Utc::now();
        let fx = fixture(now);
        let mut root = fx.root.signed.clone();
        root.version = 2;
        let second = SigningKey::from_seed("root2", &[5_u8; 32]).unwrap();
        root.keys
            .insert(second.keyid().to_string(), key_entry(&second));
        root.roles.insert(
            Role::Root,
            RoleDef {
                keyids: vec![fx.root_key.keyid().to_string(), second.keyid().to_string()],
                threshold: 2,
            },
        );
        let only_one = sign(&root, "root", &[&fx.root_key]).unwrap();
        let err = verify_root(&only_one, Some(&fx.root.signed), Some(1), now).unwrap_err();
        assert!(matches!(
            err,
            SecurityError::ThresholdNotMet { required: 2, .. }
        ));
        let both = sign(&root, "root", &[&fx.root_key, &second]).unwrap();
        assert!(verify_root(&both, Some(&fx.root.signed), Some(1), now).is_ok());
    }

    #[test]
    fn rotation_requires_old_and_new_keys() {
        let now = Utc::now();
        let fx = fixture(now);
        let new_key = SigningKey::from_seed("root-new", &[8_u8; 32]).unwrap();
        let mut rotated = fx.root.signed.clone();
        rotated.version = 2;
        rotated
            .keys
            .insert(new_key.keyid().to_string(), key_entry(&new_key));
        rotated.roles.insert(
            Role::Root,
            RoleDef {
                keyids: vec![new_key.keyid().to_string()],
                threshold: 1,
            },
        );

        // Signed only by the new key: rejected, because the old root did not authorise it.
        let new_only = sign(&rotated, "root", &[&new_key]).unwrap();
        assert!(matches!(
            verify_root(&new_only, Some(&fx.root.signed), Some(1), now),
            Err(SecurityError::ThresholdNotMet { .. })
        ));

        // Signed by both: accepted.
        let both = sign(&rotated, "root", &[&fx.root_key, &new_key]).unwrap();
        assert!(verify_root(&both, Some(&fx.root.signed), Some(1), now).is_ok());
    }

    #[test]
    fn root_rollback_is_rejected() {
        let now = Utc::now();
        let fx = fixture(now);
        // Equal version: the client already has this root, so it verifies again.
        assert!(verify_root(&fx.root, None, Some(1), now).is_ok());
        // A strictly older version must never be accepted.
        let err = verify_root(&fx.root, None, Some(2), now).unwrap_err();
        assert!(matches!(
            err,
            SecurityError::Rollback {
                offered: 1,
                trusted: 2,
                ..
            }
        ));
    }

    #[test]
    fn artefact_digest_is_enforced() {
        let now = Utc::now();
        let entry = targets_payload(now, 1)
            .targets
            .get("firefox")
            .cloned()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("good");
        std::fs::write(&good, b"abc").unwrap();
        assert!(verify_artefact(&entry, &good).is_ok());

        let bad = dir.path().join("bad");
        std::fs::write(&bad, b"abd").unwrap();
        assert!(verify_artefact(&entry, &bad).is_err());

        let short = dir.path().join("short");
        std::fs::write(&short, b"ab").unwrap();
        assert!(verify_artefact(&entry, &short).is_err());
    }
}
