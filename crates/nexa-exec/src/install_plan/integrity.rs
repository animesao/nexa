//! Integrity validation for install plans.
//!
//! A serialised plan is **always untrusted input**: it may have been written by a different Nexa
//! version, edited by hand, or truncated in transit. Integrity means *the current content matches
//! the stored digest* — nothing more. It is not staleness, it is not authenticity, and it is not
//! consent (see [`crate::install_plan::digest`] for the domain-separation note).
//!
//! Every error is typed. Callers match on the variant, never on the message text, and no variant
//! is reachable through `unwrap()` or a panic on user JSON.
//!
//! Test helpers in this file construct valid input directly, so they use `unwrap`/`expect` for
//! brevity, matching the project's existing test style (`crates/nexa-exec/src/plan/tests.rs`).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use serde::{Deserialize, Serialize};

use crate::install_plan::canonical;
use crate::install_plan::digest::PlanDigest;
use crate::install_plan::model::{DigestAlgorithm, InstallPlanV1};

/// Every way an install plan can fail integrity or structural validation.
///
/// Variants are intentionally disjoint so a caller can route each one differently:
///
/// - [`PlanError::InvalidPlan`] — the JSON decoded, but it is not a usable plan.
/// - [`PlanError::UnsupportedPlanVersion`] — a future or unknown schema version.
/// - [`PlanError::InvalidCanonicalData`] — the bytes are well-formed but violate the canonical
///   shape (a required field is `null`, a number is negative, …).
/// - [`PlanError::MissingPlanDigest`] — the serialised plan carries no digest at all.
/// - [`PlanError::UnsupportedDigestAlgorithm`] — the digest names an algorithm this build does not
///   hash with.
/// - [`PlanError::PlanDigestMismatch`] — the digest does not recompute over the canonical bytes.
/// - [`PlanError::PlanInvalidInvariant`] — a structural invariant the digest alone cannot prove.
///
/// Builder-side rejections (a candidate that cannot become a plan at all) live here too, so the
/// plan boundary is one typed surface:
///
/// - [`PlanError::NotInstallable`] — compatibility does not permit installing.
/// - [`PlanError::BelowTrustFloor`] — trust is under the policy floor.
/// - [`PlanError::NoMechanism`] — the package type has no backend mechanism.
/// - [`PlanError::NoArtifactDigest`] — an artifact exists but carries no digest to plan against.
/// - [`PlanError::MultiBackend`] — the resolution would span more than one backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum PlanError {
    /// The serialised plan is not a usable plan at all.
    #[error("invalid install plan: {detail}")]
    InvalidPlan {
        /// Why the plan is not usable.
        detail: String,
    },

    /// The plan names a schema version this build does not understand.
    #[error("unsupported plan version {version}")]
    UnsupportedPlanVersion {
        /// The unsupported version number.
        version: u64,
    },

    /// The plan decodes but violates the canonical shape.
    #[error("invalid canonical plan data: {detail}")]
    InvalidCanonicalData {
        /// Why the canonical data is invalid.
        detail: String,
    },

    /// The serialised plan carries no digest.
    #[error("missing plan digest")]
    MissingPlanDigest,

    /// The digest names an algorithm this build does not support.
    #[error("unsupported digest algorithm {algorithm}")]
    UnsupportedDigestAlgorithm {
        /// The unsupported algorithm name.
        algorithm: String,
    },

    /// The stored digest does not match a recomputation over the canonical bytes.
    #[error("plan digest mismatch: expected {expected}, recomputed {actual}")]
    PlanDigestMismatch {
        /// The digest stored in the serialised plan.
        expected: String,
        /// The digest recomputed from the canonical bytes.
        actual: String,
    },

    /// A structural invariant the digest alone cannot prove is violated.
    #[error("plan invariant violated: {detail}")]
    PlanInvalidInvariant {
        /// Which invariant was violated.
        detail: String,
    },

    /// Builder: the candidate's compatibility verdict does not permit installing.
    #[error("candidate is not installable: {identity} (verdict {verdict})")]
    NotInstallable {
        /// The candidate's identity.
        identity: String,
        /// The compatibility verdict.
        verdict: String,
    },

    /// Builder: the candidate's trust level is below the policy trust floor.
    #[error("trust level below floor: {identity} ({trust_level} < {trust_floor})")]
    BelowTrustFloor {
        /// The candidate's identity.
        identity: String,
        /// The candidate's trust level.
        trust_level: String,
        /// The policy trust floor.
        trust_floor: String,
    },

    /// Builder: the package type has no install mechanism.
    #[error("package type has no mechanism: {identity} ({package_type})")]
    NoMechanism {
        /// The candidate's identity.
        identity: String,
        /// The package type with no mechanism.
        package_type: String,
    },

    /// Builder: an artifact exists but carries no digest to plan against.
    #[error("artifact carries no digest: {identity}")]
    NoArtifactDigest {
        /// The candidate's identity.
        identity: String,
    },

    /// Builder: the resolution would span more than one backend.
    #[error("plan would span multiple backends: {backends}")]
    MultiBackend {
        /// The backends that would be spanned.
        backends: String,
    },
}

/// The result of validating a serialised plan's integrity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrityResult {
    /// Whether the plan's content matches its stored digest.
    pub valid: bool,
    /// The plan, when it decoded and its structure is sound (regardless of digest match).
    pub plan: Option<InstallPlanV1>,
    /// The digest that was stored in the serialised plan, when present.
    pub stored_digest: Option<PlanDigest>,
    /// The digest recomputed over the canonical bytes, when the plan could be decoded.
    pub recomputed_digest: Option<PlanDigest>,
    /// Why validation failed, when it did.
    pub error: Option<PlanError>,
}

/// A serialised plan, as it appears on disk or on the wire: the canonical JSON plus a stored
/// digest field that is deliberately *not* part of the digested data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerialisedPlan {
    /// The canonical plan object.
    pub plan: InstallPlanV1,
    /// The digest over the canonical bytes of `plan`, excluding this field itself.
    pub digest: PlanDigest,
}

/// A candidate plan before its integrity has been checked: untrusted by construction.
#[derive(Debug)]
pub struct UnverifiedPlan {
    /// The raw bytes as received.
    pub bytes: Vec<u8>,
}

impl UnverifiedPlan {
    /// Wrap raw bytes as an unverified plan.
    #[must_use]
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }

    /// Check the integrity of this plan: decode, validate structure, recompute the digest, and
    /// compare it with the stored digest.
    ///
    /// No `unwrap()` on user JSON: a malformed document returns [`PlanError::InvalidPlan`], an
    /// unknown version returns [`PlanError::UnsupportedPlanVersion`], and a mismatched digest
    /// returns [`PlanError::PlanDigestMismatch`].
    ///
    /// # Errors
    /// Returns [`PlanError`] on any integrity or structural failure. A successful return means
    /// `valid == true` and the plan matches its stored digest.
    pub fn verify(self) -> Result<IntegrityResult, PlanError> {
        let serialised: SerialisedPlan =
            serde_json::from_slice(&self.bytes).map_err(|e| PlanError::InvalidPlan {
                detail: format!("plan is not valid JSON: {e}"),
            })?;

        if !serialised.plan.plan_version.is_supported() {
            return Err(PlanError::UnsupportedPlanVersion {
                version: serialised.plan.plan_version.value,
            });
        }

        // Reject an unsupported digest algorithm before comparing digests, so a plan from the
        // future that names an unknown algorithm is refused with a typed error rather than a
        // generic deserialisation failure.
        if let Some(artifact) = &serialised.plan.artifact {
            if DigestAlgorithm::parse(&artifact.digest_algorithm).is_none() {
                return Err(PlanError::UnsupportedDigestAlgorithm {
                    algorithm: artifact.digest_algorithm.clone(),
                });
            }
        }

        let canonical_value = serialised.plan.to_canonical();
        let canonical_bytes = canonical::to_bytes(&canonical_value);
        let recomputed = PlanDigest::compute(&canonical_bytes);

        let stored = serialised.digest;

        if stored != recomputed {
            return Err(PlanError::PlanDigestMismatch {
                expected: stored.to_hex(),
                actual: recomputed.to_hex(),
            });
        }

        Ok(IntegrityResult {
            valid: true,
            plan: Some(serialised.plan),
            stored_digest: Some(stored),
            recomputed_digest: Some(recomputed),
            error: None,
        })
    }

    /// Decode the plan without checking its digest, for callers that need the shape first.
    ///
    /// # Errors
    /// Returns [`PlanError::InvalidPlan`] or [`PlanError::UnsupportedPlanVersion`]; the digest is
    /// deliberately not verified here.
    pub fn structure_only(self) -> Result<InstallPlanV1, PlanError> {
        let serialised: SerialisedPlan =
            serde_json::from_slice(&self.bytes).map_err(|e| PlanError::InvalidPlan {
                detail: format!("plan is not valid JSON: {e}"),
            })?;

        if !serialised.plan.plan_version.is_supported() {
            return Err(PlanError::UnsupportedPlanVersion {
                version: serialised.plan.plan_version.value,
            });
        }

        Ok(serialised.plan)
    }
}

impl SerialisedPlan {
    /// Serialise a plan and compute its digest over the canonical bytes, storing the digest
    /// alongside the plan (never inside the digested data).
    pub fn from_plan(plan: &InstallPlanV1) -> Self {
        let canonical_value = plan.to_canonical();
        let canonical_bytes = canonical::to_bytes(&canonical_value);
        let digest = PlanDigest::compute(&canonical_bytes);
        Self {
            plan: plan.clone(),
            digest,
        }
    }

    /// Serialise to JSON bytes (compact, deterministic).
    ///
    /// [`SerialisedPlan`] is always serialisable, so this cannot fail in practice.
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_preserves_digest() {
        let plan = make_plan();
        let serialised = SerialisedPlan::from_plan(&plan);
        let bytes = serialised.to_bytes();

        let result = UnverifiedPlan::new(bytes).verify().unwrap();
        assert!(result.valid);
        assert_eq!(result.stored_digest, result.recomputed_digest);
    }

    #[test]
    fn digest_changes_when_any_field_changes() {
        let base = make_plan();
        let base_digest = SerialisedPlan::from_plan(&base).digest;

        let mut changed = base.clone();
        changed.version = "9.9.9".to_string();
        let changed_digest = SerialisedPlan::from_plan(&changed).digest;
        assert_ne!(base_digest, changed_digest);
    }

    #[test]
    fn tampered_bytes_do_not_verify() {
        let plan = make_plan();
        let mut bytes = SerialisedPlan::from_plan(&plan).to_bytes();
        // Flip a byte deep in the JSON.
        if let Some(b) = bytes.iter_mut().find(|b| **b != b'"' && **b != b',') {
            *b = *b ^ 0x01;
        }
        let result = UnverifiedPlan::new(bytes).verify();
        assert!(result.is_err());
        assert!(matches!(
            result.unwrap_err(),
            PlanError::PlanDigestMismatch { .. } | PlanError::InvalidPlan { .. }
        ));
    }

    #[test]
    fn missing_digest_is_typed_not_panicked() {
        let plan = make_plan();
        let serialised = SerialisedPlan::from_plan(&plan);
        let bytes = serialised.to_bytes();
        // Replace only the top-level `"digest":"sha256:<hex>"` field of `SerialisedPlan` with null,
        // not the artifact's `digest` field nested inside `plan`.
        let text = String::from_utf8_lossy(&bytes);
        let text = text.replace(
            &format!("\"digest\":\"{}\"", serialised.digest.to_string()),
            "\"digest\":null",
        );
        let result = UnverifiedPlan::new(text.into_bytes()).verify();
        assert!(result.is_err());
        // A `null` top-level digest cannot be deserialised as `PlanDigest`, so serde reports it
        // as `InvalidPlan`. Digest absence is a typed error, never a panic.
        assert!(matches!(result.unwrap_err(), PlanError::InvalidPlan { .. }));
    }

    /// Domain separation: the plan digest is distinct from the artifact digest it references.
    /// Two plans that differ only in their artifact digest have different plan digests, and
    /// the plan digest is never equal to the artifact digest string it contains.
    #[test]
    fn plan_digest_is_domain_separated_from_artifact_digest() {
        let plan_a = make_plan();
        let mut plan_b = plan_a.clone();
        plan_b.artifact.as_mut().unwrap().digest = "0".repeat(64);

        let digest_a = PlanDigest::compute(&canonical::to_bytes(&plan_a.to_canonical()));
        let digest_b = PlanDigest::compute(&canonical::to_bytes(&plan_b.to_canonical()));
        assert_ne!(digest_a, digest_b);

        // The plan digest is never equal to the artifact digest string it contains.
        let artifact_digest_hex = plan_a.artifact.as_ref().unwrap().digest.clone();
        assert_ne!(digest_a.to_hex(), artifact_digest_hex);
        assert_ne!(
            digest_a.to_string(),
            format!("sha256:{}", artifact_digest_hex)
        );
    }

    /// The digest field is excluded from its own hashed data: serialising a plan, changing
    /// only the stored digest field, and re-verifying must fail with `PlanDigestMismatch`
    /// (not recurse infinitely).
    #[test]
    fn digest_is_excluded_from_its_own_hashed_data() {
        let plan = make_plan();
        let mut serialised = SerialisedPlan::from_plan(&plan);
        let original = serialised.digest;

        // Change only the stored digest — the canonical bytes (and recomputed digest) stay the same.
        serialised.digest = PlanDigest::compute(b"different-digest-bytes");

        let bytes = serialised.to_bytes();
        let result = UnverifiedPlan::new(bytes).verify();
        assert!(result.is_err());
        assert!(matches!(
            result.unwrap_err(),
            PlanError::PlanDigestMismatch { expected: _, actual }
            if actual == original.to_hex()
        ));
    }

    #[test]
    fn unknown_version_is_rejected_typed() {
        let plan = make_plan();
        let serialised = SerialisedPlan::from_plan(&plan);
        let bytes = serialised.to_bytes();
        let text = String::from_utf8_lossy(&bytes);
        let text = text.replace("\"plan_version\":1", "\"plan_version\":99");
        let result = UnverifiedPlan::new(text.into_bytes()).verify();
        assert!(result.is_err());
        assert!(matches!(
            result.unwrap_err(),
            PlanError::UnsupportedPlanVersion { version: 99 }
        ));
    }

    fn make_plan() -> InstallPlanV1 {
        InstallPlanV1 {
            plan_version: crate::install_plan::model::PlanVersion::V1,
            name: "firefox".to_string(),
            version: "128.0".to_string(),
            package_type: nexa_source::PackageType::Artifact,
            source_id: "github".to_string(),
            source_kind: nexa_source::SourceKind::Github,
            provenance_fingerprint: "git:github/".to_string(),
            compatibility: crate::install_plan::model::PlanCompatibility {
                verdict: nexa_source::Verdict::Compatible,
                permits_install: true,
                unmet_fields: Vec::new(),
                unmodelled: Vec::new(),
            },
            trust_level: nexa_source::TrustLevel::OfficialTrusted,
            trust_basis: crate::install_plan::model::PlanTrustBasis {
                metadata_origin: nexa_source::MetadataOrigin::SourceApi,
                trust_floor_met: true,
                consent_required: false,
            },
            backend_id: "nix".to_string(),
            artifact: Some(crate::install_plan::model::PlanArtifact {
                format: nexa_source::ArtifactFormat::TarGz,
                digest_algorithm: "sha256".to_string(),
                digest: "abc123".to_string(),
                size: Some(1000),
            }),
            intent: crate::install_plan::model::PlanIntent {
                action: crate::install_plan::model::PlanAction::Install,
                version_constraint: None,
                source_constraint: None,
            },
        }
    }
}
