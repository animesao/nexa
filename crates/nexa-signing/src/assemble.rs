//! Assembling a signed metadata chain, in the only order that is verifiable.
//!
//! Each role's payload contains the digest and length of the *next* document down (RFC-007 D4):
//!
//! ```text
//! targets.json  ──digest──►  snapshot.json  ──digest──►  timestamp.json
//! ```
//!
//! So the chain is built from the leaves upward: targets, then the snapshot that promises it,
//! then the timestamp that promises the snapshot. `root.json` is independent of the other three
//! and signs itself.
//!
//! Before anything is returned, the result is verified with the **client verifier**
//! (`nexa_security::tuf`). Metadata that Nexa produces but cannot itself accept is never written
//! to a repository, which is why the pipeline cannot "succeed" with a bug that clients would
//! later reject.

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, Utc};

use nexa_security::hash::Digest;
use nexa_security::tuf::{
    self, KeyEntry, MetaEntry, Role, RoleDef, RootPayload, Signed, SnapshotPayload, TargetEntry,
    TargetsPayload, TimestampPayload, TrustedVersions,
};

use crate::error::SigningError;
use crate::keys::{KeyPair, KeySet};

/// Expiry policy per role. Timestamp is deliberately short: it is the freshness signal, and a
/// long-lived timestamp is how freeze attacks succeed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpiryPolicy {
    /// How long `root` stays valid.
    pub root_days: i64,
    /// How long `targets` stays valid.
    pub targets_days: i64,
    /// How long `snapshot` stays valid.
    pub snapshot_days: i64,
    /// How long `timestamp` stays valid.
    pub timestamp_hours: i64,
}

impl Default for ExpiryPolicy {
    fn default() -> Self {
        Self {
            // Root rotates rarely and is the thing you most want to survive an outage.
            root_days: 365,
            targets_days: 90,
            snapshot_days: 30,
            // A client that cannot reach the repository for a day notices a frozen repo.
            timestamp_hours: 24,
        }
    }
}

impl ExpiryPolicy {
    fn expiry(&self, role: Role, now: DateTime<Utc>) -> DateTime<Utc> {
        match role {
            Role::Root => now + Duration::days(self.root_days),
            Role::Targets => now + Duration::days(self.targets_days),
            Role::Snapshot => now + Duration::days(self.snapshot_days),
            Role::Timestamp => now + Duration::hours(self.timestamp_hours),
        }
    }
}

/// Build `root.json` that trusts exactly the keys in `set`.
///
/// # Errors
/// Serialisation failures.
pub fn root_payload(
    set: &KeySet,
    version: u64,
    policy: &ExpiryPolicy,
    now: DateTime<Utc>,
) -> RootPayload {
    let mut keys = BTreeMap::new();
    let mut roles = BTreeMap::new();
    for role in Role::ALL_ROLES {
        let pair = set.get(role);
        keys.insert(
            pair.keyid().to_string(),
            KeyEntry {
                keyval: pair.signing_key().public_key().to_hex(),
                scheme: "ed25519".into(),
            },
        );
        roles.insert(
            role,
            RoleDef {
                keyids: vec![pair.keyid().to_string()],
                threshold: 1,
            },
        );
    }
    RootPayload {
        spec_version: "1.0.0".into(),
        version,
        consistent_snapshot: true,
        keys,
        roles,
        expires: policy.expiry(Role::Root, now),
    }
}

/// Sign `root.json` with the root key.
///
/// # Errors
/// [`SigningError::Assembly`] when canonicalisation fails.
pub fn sign_root(
    set: &KeySet,
    version: u64,
    policy: &ExpiryPolicy,
    now: DateTime<Utc>,
) -> Result<Signed<RootPayload>, SigningError> {
    let payload = root_payload(set, version, policy, now);
    sign_payload(&payload, "root", set.get(Role::Root))
}

/// Assemble and sign the whole chain.
///
/// `targets` is the package list. `versions` are the versions the new documents should carry;
/// callers increment them, because a client rejects a version that went backwards.
///
/// # Errors
/// Assembly or self-verification failure. The error explains which role failed and why, because
/// the caller is about to refuse to publish.
pub fn sign_chain(
    set: &KeySet,
    targets: Vec<TargetEntry>,
    versions: ChainVersions,
    policy: &ExpiryPolicy,
    now: DateTime<Utc>,
) -> Result<SignedChain, SigningError> {
    // 1. Targets: the leaves.
    let mut entries = BTreeMap::new();
    for entry in targets {
        if entry.id.is_empty() || entry.path.is_empty() {
            return Err(SigningError::Invalid(format!(
                "target `{}` has an empty id or path",
                entry.id
            )));
        }
        if Digest::parse(&entry.sha256).is_err() {
            return Err(SigningError::Invalid(format!(
                "target `{}` has a malformed sha256",
                entry.id
            )));
        }
        if entries.insert(entry.id.clone(), entry).is_some() {
            return Err(SigningError::Invalid(
                "the same target id appears twice".into(),
            ));
        }
    }
    let targets_payload = TargetsPayload {
        version: versions.targets,
        expires: policy.expiry(Role::Targets, now),
        targets: entries,
    };
    let targets = sign_payload(&targets_payload, "targets", set.get(Role::Targets))?;
    let targets_bytes = signed_bytes(&targets)?;

    // 2. Snapshot: promises the exact bytes of targets.
    let mut meta = BTreeMap::new();
    meta.insert(
        "targets".to_string(),
        MetaEntry {
            version: targets_payload.version,
            sha256: Digest::sha256(&targets_bytes).to_string(),
            length: length_of(&targets_bytes),
        },
    );
    let snapshot_payload = SnapshotPayload {
        version: versions.snapshot,
        expires: policy.expiry(Role::Snapshot, now),
        meta,
    };
    let snapshot = sign_payload(&snapshot_payload, "snapshot", set.get(Role::Snapshot))?;
    let snapshot_bytes = signed_bytes(&snapshot)?;

    // 3. Timestamp: promises the exact bytes of snapshot.
    let mut meta = BTreeMap::new();
    meta.insert(
        "snapshot".to_string(),
        MetaEntry {
            version: snapshot_payload.version,
            sha256: Digest::sha256(&snapshot_bytes).to_string(),
            length: length_of(&snapshot_bytes),
        },
    );
    let timestamp_payload = TimestampPayload {
        version: versions.timestamp,
        expires: policy.expiry(Role::Timestamp, now),
        meta,
    };
    let timestamp = sign_payload(&timestamp_payload, "timestamp", set.get(Role::Timestamp))?;

    // 4. Root: independent, signs itself.
    let root = sign_root(set, versions.root, policy, now)?;

    let chain = SignedChain {
        root,
        targets,
        snapshot,
        timestamp,
        targets_bytes,
        snapshot_bytes,
    };
    chain.verify(now)?;
    Ok(chain)
}

/// Versions to stamp into a freshly signed chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChainVersions {
    /// Root metadata version.
    pub root: u64,
    /// Targets version.
    pub targets: u64,
    /// Snapshot version.
    pub snapshot: u64,
    /// Timestamp version.
    pub timestamp: u64,
}

impl ChainVersions {
    /// The next generation after `previous`.
    ///
    /// Every role advances together when the whole chain is re-signed, which keeps the
    /// relationship between the versions obvious in an audit.
    #[must_use]
    pub fn after(previous: &TrustedVersions) -> Self {
        Self {
            root: previous.root.unwrap_or(0) + 1,
            targets: previous.targets.unwrap_or(0) + 1,
            snapshot: previous.snapshot.unwrap_or(0) + 1,
            timestamp: previous.timestamp.unwrap_or(0) + 1,
        }
    }

    /// The first generation of a new repository.
    #[must_use]
    pub fn first() -> Self {
        Self::after(&TrustedVersions::default())
    }

    /// The versions as they are persisted between runs.
    #[must_use]
    pub fn trusted(&self, now: DateTime<Utc>) -> TrustedVersions {
        TrustedVersions {
            root: Some(self.root),
            timestamp: Some(self.timestamp),
            snapshot: Some(self.snapshot),
            targets: Some(self.targets),
            last_update: Some(now),
        }
    }
}

/// A signed chain, with the exact bytes that were signed.
#[derive(Debug)]
pub struct SignedChain {
    /// `root.json`.
    pub root: Signed<RootPayload>,
    /// `targets.json`.
    pub targets: Signed<TargetsPayload>,
    /// `snapshot.json`.
    pub snapshot: Signed<SnapshotPayload>,
    /// `timestamp.json`.
    pub timestamp: Signed<TimestampPayload>,
    targets_bytes: Vec<u8>,
    snapshot_bytes: Vec<u8>,
}

impl SignedChain {
    /// Run the client verifier over this chain.
    ///
    /// # Errors
    /// [`SigningError::SelfVerification`] when the produced metadata would be rejected by a
    /// client. This is a bug in the producer, not in the operator's input.
    pub fn verify(&self, now: DateTime<Utc>) -> Result<(), SigningError> {
        tuf::verify_root(
            &self.root,
            Some(&self.root.signed),
            Some(self.root.signed.version),
            now,
        )
        .map_err(|error| SigningError::SelfVerification(format!("root: {error}")))?;
        tuf::verify_update(
            &self.root.signed,
            &self.timestamp,
            &self.snapshot,
            &self.targets,
            &TrustedVersions::default(),
            now,
        )
        .map_err(|error| SigningError::SelfVerification(error.to_string()))?;
        Ok(())
    }

    /// The serialised documents, ready to be written as files.
    ///
    /// # Errors
    /// Serialisation failures.
    pub fn documents(&self) -> Result<Vec<(String, Vec<u8>)>, SigningError> {
        Ok(vec![
            (
                "root.json".into(),
                serde_json::to_vec_pretty(&self.root).map_err(assembly)?,
            ),
            (
                "targets.json".into(),
                serde_json::to_vec_pretty(&self.targets).map_err(assembly)?,
            ),
            (
                "snapshot.json".into(),
                serde_json::to_vec_pretty(&self.snapshot).map_err(assembly)?,
            ),
            (
                "timestamp.json".into(),
                serde_json::to_vec_pretty(&self.timestamp).map_err(assembly)?,
            ),
        ])
    }

    /// The versions this chain carries.
    #[must_use]
    pub fn versions(&self) -> TrustedVersions {
        TrustedVersions {
            root: Some(self.root.signed.version),
            targets: Some(self.targets.signed.version),
            snapshot: Some(self.snapshot.signed.version),
            timestamp: Some(self.timestamp.signed.version),
            last_update: Some(Utc::now()),
        }
    }
}

fn sign_payload<T>(payload: &T, doc_type: &str, key: &KeyPair) -> Result<Signed<T>, SigningError>
where
    T: serde::Serialize + Clone,
{
    tuf::sign(payload, doc_type, &[key.signing_key()])
        .map_err(|error| SigningError::Assembly(format!("signing {doc_type}: {error}")))
}

fn signed_bytes<T: serde::Serialize>(doc: &Signed<T>) -> Result<Vec<u8>, SigningError> {
    // The signature covers the canonical form of `signed` alone, which is what the verifier
    // hashes. Use the same function so the digest can never drift from the signed bytes.
    tuf::canonical_bytes(&doc.signed).map_err(|error| SigningError::Assembly(error.to_string()))
}

fn length_of(bytes: &[u8]) -> u64 {
    u64::try_from(bytes.len()).unwrap_or(u64::MAX)
}

fn assembly(error: serde_json::Error) -> SigningError {
    SigningError::Assembly(error.to_string())
}
