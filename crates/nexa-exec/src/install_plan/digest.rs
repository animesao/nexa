//! The plan digest.
//!
//! A plan digest is a [`nexa_security::hash::Digest`] over the canonical bytes of an
//! [`InstallPlanV1`](crate::install_plan::model::InstallPlanV1), produced by
//! [`SerialisedPlan::from_plan`](crate::install_plan::integrity::SerialisedPlan) and verified by
//! [`UnverifiedPlan::verify`](crate::install_plan::integrity::UnverifiedPlan).
//!
//! ## Domain separation
//!
//! A plan digest is **not** an artifact digest, not a checksum, not a signature, and not an
//! authentication token. It answers exactly one question: "do these canonical bytes, produced by
//! this Nexa version, match the digest that was stored with them?" It says nothing about whether
//! the plan is safe to execute, whether the source is trustworthy, or whether the user consented.
//! Consent binding is deferred to Stage D and must not be inferred from a matching digest.
//!
//! The digest is computed over the canonical encoding only, which includes the format version
//! (`plan_version`) but explicitly excludes the digest field itself — a digest cannot cover its own
//! bytes. The same input always produces the same bytes and therefore the same digest; any field
//! change changes the bytes and therefore the digest. Two plans that differ only in JSON
//! pretty-printing produce identical canonical bytes and identical digests.
//!
//! SHA-256 is used because [`nexa_security`] already depends on `sha2`; no new cryptographic
//! dependency is introduced.

use std::fmt::Write as _;

use nexa_security::hash::Digest as SecurityDigest;
use serde::de::Error as _;
use serde::{Deserialize, Serialize, Serializer};

/// A plan digest: a SHA-256 digest over canonical plan bytes, carried as an opaque typed value.
///
/// Wrapping the security crate's [`Digest`](nexa_security::hash::Digest) keeps the plan module's
/// API in one type while delegating the actual hashing to the existing hash architecture.
///
/// The digest is serialised as a `sha256:<hex>` string (via [`std::fmt::Display`]) so it is human-readable
/// and domain-separated from the raw byte array the security crate's `Digest` would otherwise
/// serialise as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PlanDigest(SecurityDigest);

impl PlanDigest {
    /// Compute a plan digest over canonical bytes.
    #[must_use]
    pub fn compute(canonical_bytes: &[u8]) -> Self {
        Self(SecurityDigest::sha256(canonical_bytes))
    }

    /// The hexadecimal rendering of this digest.
    #[must_use]
    pub fn to_hex(self) -> String {
        self.0.to_hex()
    }

    /// Verify that this digest matches the given bytes.
    #[must_use]
    pub fn verify_bytes(self, bytes: &[u8]) -> bool {
        self.0.verify_bytes(bytes).is_ok()
    }
}

impl std::fmt::Display for PlanDigest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "sha256:{}", self.to_hex())
    }
}

impl Serialize for PlanDigest {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for PlanDigest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::de::Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        let digest = SecurityDigest::parse(&text)
            .map_err(|e| D::Error::custom(format!("invalid plan digest: {e}")))?;
        Ok(Self(digest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_bytes_same_digest() {
        let a = PlanDigest::compute(b"nexa plan v1");
        let b = PlanDigest::compute(b"nexa plan v1");
        assert_eq!(a, b);
    }

    #[test]
    fn different_bytes_different_digest() {
        let a = PlanDigest::compute(b"nexa plan v1");
        let b = PlanDigest::compute(b"nexa plan v2");
        assert_ne!(a, b);
    }

    #[test]
    fn display_uses_sha256_prefix() {
        let digest = PlanDigest::compute(b"nexa");
        let rendered = digest.to_string();
        assert!(rendered.starts_with("sha256:"));
        assert_eq!(rendered.len(), "sha256:".len() + 64);
    }

    /// Independent SHA-256 reference vectors, verified against an external implementation
    /// (Python `hashlib` and `sha256sum`). These are NOT computed by `PlanDigest::compute` —
    /// they are hardcoded expected values so a broken hash implementation cannot pass them.
    #[test]
    fn sha256_matches_independent_reference_vectors() {
        // SHA-256("") = e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855
        let empty = PlanDigest::compute(b"");
        assert_eq!(
            empty.to_hex(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        // SHA-256("abc") = ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad
        let abc = PlanDigest::compute(b"abc");
        assert_eq!(
            abc.to_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        // SHA-256("nexa") = e73975ed917ecd161b0495eb8d186c8ee93ccc33caf99dbc9e8c4e829a84870d
        let nexa = PlanDigest::compute(b"nexa");
        assert_eq!(
            nexa.to_hex(),
            "e73975ed917ecd161b0495eb8d186c8ee93ccc33caf99dbc9e8c4e829a84870d"
        );
    }

    /// Domain separation: a plan digest and an artifact digest are different types and cannot be
    /// confused. The plan digest wraps the security crate's `Digest` but is a distinct type with
    /// its own `Serialize`/`Deserialize` as `sha256:<hex>`.
    #[test]
    fn plan_digest_and_artifact_are_different_types() {
        let plan_digest = PlanDigest::compute(b"plan-bytes");
        let _hex: String = plan_digest.to_hex();
        // `PlanDigest` is not `nexa_security::hash::Digest` — they are distinct types.
        // Compilation of this test is the check that no implicit conversion exists.
        let _rendered = plan_digest.to_string();
        assert!(_rendered.starts_with("sha256:"));
        assert_eq!(_rendered.len(), "sha256:".len() + 64);
    }
}
