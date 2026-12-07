//! First-use trust: deciding whether a root metadata document may become the root of trust.
//!
//! TUF solves the *update* problem: given a root you already trust, every later metadata file can
//! be authenticated. It does not solve the *initial* problem. Whatever root arrives first over the
//! network is either accepted blindly or compared against something the user already had.
//!
//! Nexa refuses the blind version. A repository's first root is accepted only when its
//! fingerprint matches one the user supplied (`nexa repo add --root-key <fingerprint>`), or when
//! the user explicitly asked for trust on first use (`--trust-on-first-use`). Once a root is
//! trusted, later roots go through the TUF rotation rules in [`nexa_security::tuf::verify_root`],
//! which require the old *and* the new root keys to have signed the change.

use std::collections::BTreeMap;

use nexa_security::hash::Digest;
use nexa_security::tuf::{KeyEntry, Role, RootPayload};

/// A root document reduced to the thing a user can compare out of band.
///
/// The fingerprint covers exactly the keys the root role trusts, sorted by key id: two operators
/// comparing fingerprints are comparing the set of keys that can change the root. It deliberately
/// does not cover the version or expiry, so a refresh of root metadata away from a signing session
/// does not look like a different root of trust.
#[must_use]
pub fn root_fingerprint(root: &RootPayload) -> String {
    let mut material = String::from("nexa-root-fingerprint-v1\n");
    if let Some(def) = root.roles.get(&Role::Root) {
        let mut keyids: Vec<&String> = def.keyids.iter().collect();
        keyids.sort();
        for keyid in keyids {
            material.push_str(keyid);
            material.push(':');
            material.push_str(
                root.keys
                    .get(keyid)
                    .map_or("<missing>", |entry: &KeyEntry| entry.keyval.as_str()),
            );
            material.push('\n');
        }
    }
    // Hex, without an algorithm prefix: this value is read aloud and copied by hand.
    Digest::sha256(material.as_bytes()).to_hex()
}

/// The current SHA-256 fingerprint of every root role key, keyed by key id.
///
/// Shown by `nexa repo list --json` so an operator can publish what users should pin.
#[must_use]
pub fn root_key_fingerprints(root: &RootPayload) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(def) = root.roles.get(&Role::Root) {
        for keyid in &def.keyids {
            if let Some(entry) = root.keys.get(keyid) {
                out.insert(
                    keyid.clone(),
                    Digest::sha256(entry.keyval.as_bytes()).to_hex(),
                );
            }
        }
    }
    out
}

/// Why a first root was accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstUse {
    /// The fingerprint matched one the user pinned.
    PinnedFingerprint,
    /// The user asked for trust on first use for this repository.
    TrustOnFirstUse,
}

/// Whether `candidate` may become the root of trust when nothing is trusted yet.
///
/// # Errors
/// [`TrustRefusal::NoPinnedKey`] when nothing was pinned and first use was not allowed; the
/// message names the fingerprint to pin, so the user can confirm it out of band and retry.
pub fn accept_first_root(
    candidate: &RootPayload,
    pinned_fingerprints: &[String],
    trust_on_first_use: bool,
) -> Result<FirstUse, TrustRefusal> {
    let fingerprint = root_fingerprint(candidate);
    if pinned_fingerprints
        .iter()
        .any(|pinned| pinned.eq_ignore_ascii_case(&fingerprint))
    {
        return Ok(FirstUse::PinnedFingerprint);
    }
    if !pinned_fingerprints.is_empty() {
        // Something *was* pinned and it does not match: this is either a misconfigured pin, a
        // substituted root, or a provider that rotated root keys before this client ever synced.
        // All three need a human, so first-use consent does not apply.
        return Err(TrustRefusal::FingerprintMismatch {
            expected: pinned_fingerprints.to_vec(),
            found: fingerprint,
        });
    }
    if trust_on_first_use {
        return Ok(FirstUse::TrustOnFirstUse);
    }
    Err(TrustRefusal::NoPinnedKey { fingerprint })
}

/// A refused first-use decision.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TrustRefusal {
    /// No fingerprint was pinned and trust on first use was not requested.
    #[error(
        "repository root is not trusted yet and no root key fingerprint was pinned; confirm \
         `{fingerprint}` out of band and re-run with `--root-key {fingerprint}`, or accept the \
         risk explicitly with `--trust-on-first-use`"
    )]
    NoPinnedKey {
        /// The fingerprint the server's root actually has.
        fingerprint: String,
    },

    /// A fingerprint was pinned, but this root is not it.
    #[error(
        "root metadata fingerprint `{found}` does not match any pinned fingerprint {expected:?}; \
         refusing to adopt a root of trust that changed before the first successful sync"
    )]
    FingerprintMismatch {
        /// What was pinned.
        expected: Vec<String>,
        /// What arrived.
        found: String,
    },
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use nexa_security::signing::SigningKey;
    use nexa_security::tuf::{RoleDef, sign};

    use super::*;

    fn root(seed: u8) -> RootPayload {
        let key = SigningKey::from_seed("root", &[seed; 32]).unwrap();
        RootPayload {
            spec_version: "1.0.0".into(),
            version: 1,
            consistent_snapshot: true,
            keys: BTreeMap::from([(
                key.keyid().to_string(),
                KeyEntry {
                    keyval: key.public_key().to_hex(),
                    scheme: "ed25519".into(),
                },
            )]),
            roles: BTreeMap::from([(
                Role::Root,
                RoleDef {
                    keyids: vec![key.keyid().to_string()],
                    threshold: 1,
                },
            )]),
            expires: chrono::Utc::now() + chrono::Duration::days(1),
        }
    }

    #[test]
    fn fingerprint_ignores_version_and_expiry() {
        let mut first = root(1);
        let before = root_fingerprint(&first);
        first.version = 7;
        first.expires += chrono::Duration::days(30);
        assert_eq!(before, root_fingerprint(&first));
    }

    #[test]
    fn fingerprint_changes_with_the_key() {
        assert_ne!(root_fingerprint(&root(1)), root_fingerprint(&root(2)));
    }

    #[test]
    fn a_matching_pin_is_accepted() {
        let candidate = root(1);
        let pinned = vec![root_fingerprint(&candidate)];
        assert_eq!(
            accept_first_root(&candidate, &pinned, false).unwrap(),
            FirstUse::PinnedFingerprint
        );
    }

    #[test]
    fn a_pin_is_compared_case_insensitively() {
        let candidate = root(1);
        let pinned = vec![root_fingerprint(&candidate).to_uppercase()];
        assert!(accept_first_root(&candidate, &pinned, false).is_ok());
    }

    #[test]
    fn a_different_pin_refuses_even_with_first_use_consent() {
        let pinned = vec![root_fingerprint(&root(2))];
        let error = accept_first_root(&root(1), &pinned, true).unwrap_err();
        assert!(matches!(error, TrustRefusal::FingerprintMismatch { .. }));
    }

    #[test]
    fn nothing_pinned_requires_explicit_first_use() {
        let candidate = root(1);
        let error = accept_first_root(&candidate, &[], false).unwrap_err();
        assert!(error.to_string().contains(&root_fingerprint(&candidate)));
        assert_eq!(
            accept_first_root(&candidate, &[], true).unwrap(),
            FirstUse::TrustOnFirstUse
        );
    }

    #[test]
    fn key_fingerprints_are_listed_per_root_key() {
        let payload = root(1);
        let listed = root_key_fingerprints(&payload);
        assert_eq!(listed.len(), 1);
        let (keyid, fingerprint) = listed.iter().next().unwrap();
        assert_eq!(keyid, "root");
        assert_eq!(fingerprint.len(), 64);
    }

    #[test]
    fn a_signed_root_round_trips_through_the_fingerprint() {
        // The fingerprint is taken from the payload, so the signature must not change it.
        let payload = root(1);
        let key = SigningKey::from_seed("root", &[1_u8; 32]).unwrap();
        let signed = sign(&payload, "root", &[&key]).unwrap();
        assert_eq!(root_fingerprint(&signed.signed), root_fingerprint(&payload));
    }
}
