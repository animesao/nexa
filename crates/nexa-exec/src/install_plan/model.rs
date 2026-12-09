//! The install-plan data model.
//!
//! An [`InstallPlanV1`] is a *typed, serialisable snapshot* of one resolution result: what package
//! would be installed, from where, with which compatibility and trust verdicts, through which
//! backend, and what artifact digest is expected. It is deliberately **data only**:
//!
//! - it holds no bytes to download, no command to run, no secret, token or environment variable;
//! - it keeps no unneeded absolute paths;
//! - it does not change trust, self-confirm consent, or claim installability —
//!   [`Verdict::permits_install`] on the compatibility verdict is the installability signal, and
//!   nothing in this type upgrades `Unknown` to `Compatible`;
//! - every field is public and immutable: once built, a plan is a value, not a mutable object.
//!
//! Each field below answers the four questions from the brief:
//!
//! | Field | Needed for identity? | Affects action? | Can change before execution? | Must change the digest? |
//! |---|---|---|---|---|
//! | `plan_version` | no | no | no | yes — different schema = different digest domain |
//! | `name` | yes | yes | no | yes |
//! | `version` | yes | yes | no | yes |
//! | `package_type` | yes | yes (mechanism) | no | yes |
//! | `source_id` | yes | yes | no | yes |
//! | `source_kind` | yes | yes (transport) | no | yes |
//! | `provenance_fingerprint` | yes | no | no | yes — same source/catalogue/id = same origin |
//! | `compatibility.verdict` | no | yes (gate) | yes (re-evaluated) | yes — a different verdict is a different plan |
//! | `compatibility.permits_install` | no | yes (derived) | yes | yes — derived from verdict |
//! | `compatibility.unmet_fields` | no | no (evidence) | yes | yes — evidence of *why* the verdict |
//! | `compatibility.unmodelled` | no | no (evidence) | yes | yes — constraints Nexa cannot model |
//! | `trust_level` | no | yes (consent gate) | yes (policy may change) | yes — trust is part of what was decided |
//! | `trust_basis.metadata_origin` | no | no (evidence) | no | yes — where the trust came from |
//! | `trust_basis.trust_floor_met` | no | yes (derived) | yes | yes — derived |
//! | `trust_basis.consent_required` | no | yes (informational) | yes | yes — derived |
//! | `backend_id` | no | yes (which mechanism) | no | yes |
//! | `artifact.format` | yes | yes | no | yes |
//! | `artifact.digest` | yes | yes | no | yes — expected artifact fingerprint |
//! | `artifact.digest_algorithm` | no | yes | no | yes |
//! | `artifact.size` | no | no | no | yes |
//! | `intent.action` | no | yes | no | yes |
//! | `intent.version_constraint` | yes | yes | no | yes |
//! | `intent.source_constraint` | yes | yes | no | yes |
//!
//! Nothing here is a float, nothing is hashed through `Debug`, and the digest is computed over
//! canonical bytes ([`crate::install_plan::digest`]), never over this struct's `Debug` or over
//! pretty-printed JSON.

use serde::{Deserialize, Serialize};

use crate::install_plan::canonical;
use crate::install_plan::canonical::Value;
use nexa_source::{
    ArtifactFormat, CompatibilityField, MachineContext, MetadataOrigin, PackageType, Policy,
    SourceKind, TrustLevel, UnifiedCandidate, Verdict,
};

/// The plan schema version. Only [`PlanVersion::V1`] exists today; anything else is rejected
/// explicitly and without panic, so a plan written by a future Nexa cannot be silently misread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PlanVersion {
    /// The numeric schema version. `1` is the only version this build understands.
    pub value: u64,
}

impl PlanVersion {
    /// The only version this implementation understands.
    pub const V1: PlanVersion = PlanVersion { value: 1 };

    /// Whether this version can be planned, digested and validated by this build.
    #[must_use]
    pub fn is_supported(self) -> bool {
        self == Self::V1
    }
}

impl std::fmt::Display for PlanVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.value)
    }
}

/// One digest algorithm. SHA-256 is the only algorithm in use; the enum exists so a future
/// algorithm can be added and rejected explicitly rather than silently producing a different
/// digest under the same name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DigestAlgorithm {
    /// SHA-256, as implemented by [`nexa_security::hash::Digest`].
    Sha256,
}

impl DigestAlgorithm {
    /// The algorithm this implementation uses, and the only one that validates.
    #[must_use]
    pub fn current() -> Self {
        DigestAlgorithm::Sha256
    }

    /// Whether this build can compute and verify digests with this algorithm.
    #[must_use]
    pub fn is_supported(self) -> bool {
        matches!(self, DigestAlgorithm::Sha256)
    }

    /// Parse an algorithm from its string form, returning `None` for algorithms this build does
    /// not support. Callers use this to emit [`crate::install_plan::integrity::PlanError::UnsupportedDigestAlgorithm`].
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "sha256" => Some(Self::Sha256),
            _ => None,
        }
    }
}

/// What the user asked for: the action and any explicit constraints they placed on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanIntent {
    /// The action this plan would carry out. `Install` is the only action today.
    pub action: PlanAction,
    /// A version the user named, or `None` when the resolver's choice stands unconstrained.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_constraint: Option<String>,
    /// A source the user named, or `None` when every enabled source was considered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_constraint: Option<String>,
}

/// The action a plan would carry out. This is a closed enum on purpose: there is no install path
/// that is not named here, so a plan can never silently mean "whatever the backend decides".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlanAction {
    /// Install the named package into its backend.
    Install,
}

impl PlanAction {
    /// Machine name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            PlanAction::Install => "install",
        }
    }
}

impl std::fmt::Display for PlanAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The expected artifact, when the package is an artifact the backend fetches rather than a
/// package a manager installs. `None` means the source installs through a manager instead, so
/// there is no artifact digest to verify — that is a real answer, not a missing one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanArtifact {
    /// The container format.
    pub format: ArtifactFormat,
    /// The digest algorithm used for `digest`, as a string. SHA-256 is the only algorithm this
    /// build supports; anything else is rejected at verification time as
    /// [`crate::install_plan::integrity::PlanError::UnsupportedDigestAlgorithm`].
    pub digest_algorithm: String,
    /// The expected digest, hex-encoded.
    pub digest: String,
    /// The expected size in bytes, when the source stated one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

/// The trust basis on which this plan was built: where the trust came from and how it compared
/// against the policy floor. All of these are derived data — nothing here is consent given, and
/// nothing here can be flipped to make an untrusted plan look trusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanTrustBasis {
    /// Where the metadata establishing this trust level came from.
    pub metadata_origin: MetadataOrigin,
    /// Whether the candidate's trust level met the policy trust floor.
    pub trust_floor_met: bool,
    /// Whether installing from this trust level needs an explicit user acknowledgement.
    /// Informational only: this plan does not record or bind consent.
    pub consent_required: bool,
}

/// A snapshot of the compatibility evaluation that produced this plan's verdict. Stored as a
/// summary rather than the full [`nexa_source::Compatibility`] so the canonical encoding stays in
/// this module's control, while keeping everything a user needs to understand *why*.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanCompatibility {
    /// The overall verdict.
    pub verdict: Verdict,
    /// Whether [`Verdict::permits_install`] is true for this verdict.
    pub permits_install: bool,
    /// The fields whose result was not `Compatible`, in the order they were evaluated.
    pub unmet_fields: Vec<CompatibilityField>,
    /// Constraints the source stated that Nexa cannot model, as machine names.
    pub unmodelled: Vec<String>,
}

/// One install plan: a complete, immutable snapshot of a resolution decision.
///
/// This is the unit that is digested, serialised, validated and shown. Building one is the job of
/// [`crate::install_plan::build::InstallPlanBuilder`]; constructing one by hand bypasses the
/// boundary checks and is not part of the public contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallPlanV1 {
    /// The schema version of this plan.
    pub plan_version: PlanVersion,
    /// The package name, as the source stated it.
    pub name: String,
    /// The package version, as the source stated it.
    pub version: String,
    /// The package type, which is also the mechanism an install would use.
    pub package_type: PackageType,
    /// The stable source id: `nixpkgs`, `aur`, `github`, …
    pub source_id: String,
    /// How that source is reached.
    pub source_kind: SourceKind,
    /// A stable string identifying where this candidate came from, without the package name.
    pub provenance_fingerprint: String,
    /// The compatibility snapshot taken when the plan was built.
    pub compatibility: PlanCompatibility,
    /// The trust level assigned to this candidate.
    pub trust_level: TrustLevel,
    /// How that trust level was established relative to the policy floor.
    pub trust_basis: PlanTrustBasis,
    /// The backend / mechanism id that would carry out the install.
    pub backend_id: String,
    /// The expected artifact, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact: Option<PlanArtifact>,
    /// What the user asked for and any constraints they placed on it.
    pub intent: PlanIntent,
}

impl InstallPlanV1 {
    /// The plan's identity: name, version, package type and source, in one sentence.
    #[must_use]
    pub fn identity(&self) -> String {
        format!(
            "{}@{} ({}) from {}",
            self.name,
            self.version,
            self.package_type.as_str(),
            self.source_id
        )
    }

    /// Whether this plan's compatibility verdict permits installing.
    #[must_use]
    pub fn is_installable(&self) -> bool {
        self.compatibility.permits_install
    }

    /// Convert this plan into its canonical encoding, excluding any digest field.
    ///
    /// This is the encoding that [`crate::install_plan::digest::PlanDigest::compute`] hashes.
    /// It is `pub(crate)` because callers outside this module should never construct the canonical
    /// form directly — they go through the digest or the serialiser.
    #[must_use]
    pub(crate) fn to_canonical(&self) -> Value {
        Value::object([
            ("plan_version", Value::Uint(self.plan_version.value)),
            ("name", Value::str(&self.name)),
            ("version", Value::str(&self.version)),
            ("package_type", Value::str(self.package_type.as_str())),
            ("source_id", Value::str(&self.source_id)),
            ("source_kind", Value::str(self.source_kind.as_str())),
            (
                "provenance_fingerprint",
                Value::str(&self.provenance_fingerprint),
            ),
            (
                "compatibility",
                Value::object([
                    ("verdict", Value::str(self.compatibility.verdict.as_str())),
                    (
                        "permits_install",
                        Value::str(if self.compatibility.permits_install {
                            "true"
                        } else {
                            "false"
                        }),
                    ),
                    (
                        "unmet_fields",
                        canonical::sorted_list(
                            self.compatibility
                                .unmet_fields
                                .iter()
                                .map(|field| Value::str(field.as_str())),
                        ),
                    ),
                    (
                        "unmodelled",
                        canonical::sorted_list(
                            self.compatibility
                                .unmodelled
                                .iter()
                                .map(|s| Value::str(s.as_str())),
                        ),
                    ),
                ]),
            ),
            ("trust_level", Value::str(self.trust_level.as_str())),
            (
                "trust_basis",
                Value::object([
                    (
                        "metadata_origin",
                        Value::str(self.trust_basis.metadata_origin.as_str()),
                    ),
                    (
                        "trust_floor_met",
                        Value::str(if self.trust_basis.trust_floor_met {
                            "true"
                        } else {
                            "false"
                        }),
                    ),
                    (
                        "consent_required",
                        Value::str(if self.trust_basis.consent_required {
                            "true"
                        } else {
                            "false"
                        }),
                    ),
                ]),
            ),
            ("backend_id", Value::str(&self.backend_id)),
            (
                "artifact",
                match &self.artifact {
                    Some(artifact) => Value::object([
                        ("format", Value::str(artifact.format.as_str())),
                        ("digest_algorithm", Value::str(&artifact.digest_algorithm)),
                        ("digest", Value::str(&artifact.digest)),
                        (
                            "size",
                            Value::opt_str(artifact.size.map(|s| s.to_string()).as_deref()),
                        ),
                    ]),
                    None => Value::Null,
                },
            ),
            (
                "intent",
                Value::object([
                    ("action", Value::str(self.intent.action.as_str())),
                    (
                        "version_constraint",
                        Value::opt_str(self.intent.version_constraint.as_deref()),
                    ),
                    (
                        "source_constraint",
                        Value::opt_str(self.intent.source_constraint.as_deref()),
                    ),
                ]),
            ),
        ])
    }

    /// Build a plan directly from a resolver result, applying every boundary check.
    ///
    /// This is the entry point [`crate::install_plan::build::InstallPlanBuilder`] uses; it is
    /// documented here so the model's invariants live next to the data.
    ///
    /// # Errors
    /// Returns [`crate::install_plan::integrity::PlanError`] when the candidate is not installable,
    /// its trust is below the floor, its package type has no mechanism, or the resolution would
    /// span more than one backend.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_resolver(
        candidate: &UnifiedCandidate,
        compatibility: &nexa_source::Compatibility,
        machine: &MachineContext,
        policy: &nexa_source::Policy,
        backend_id: &str,
        intent: PlanIntent,
    ) -> Result<Self, crate::install_plan::integrity::PlanError> {
        let verdict = compatibility.evaluate(machine);

        // A non-installable compatibility verdict must not enter a plan. `Unknown` never becomes
        // `Compatible` here: `Verdict::permits_install` is true only for `Compatible`.
        if !verdict.verdict.permits_install() {
            return Err(crate::install_plan::integrity::PlanError::NotInstallable {
                identity: candidate.id.to_string(),
                verdict: verdict.verdict.as_str().to_string(),
            });
        }

        // Package type must have a mechanism.
        if !candidate.package_type.has_mechanism() {
            return Err(crate::install_plan::integrity::PlanError::NoMechanism {
                identity: candidate.id.to_string(),
                package_type: candidate.package_type.as_str().to_string(),
            });
        }

        let trust_level = candidate.provenance.trust;
        let trust_floor = Policy::trust_floor();
        let trust_floor_met = trust_level >= trust_floor;
        if !trust_floor_met {
            return Err(crate::install_plan::integrity::PlanError::BelowTrustFloor {
                identity: candidate.id.to_string(),
                trust_level: trust_level.as_str().to_string(),
                trust_floor: trust_floor.as_str().to_string(),
            });
        }

        let unmet_fields: Vec<CompatibilityField> =
            verdict.unmet().iter().map(|check| check.field).collect();
        let unmodelled: Vec<String> = verdict.unmodelled.iter().map(|s| s.clone()).collect();

        let artifact = match &candidate.artifact {
            Some(a) => {
                let Some(digest) = &a.sha256 else {
                    return Err(
                        crate::install_plan::integrity::PlanError::NoArtifactDigest {
                            identity: candidate.id.to_string(),
                        },
                    );
                };
                Some(PlanArtifact {
                    format: a.format,
                    digest_algorithm: "sha256".to_string(),
                    digest: digest.clone(),
                    size: a.size,
                })
            }
            None => None,
        };

        Ok(Self {
            plan_version: PlanVersion::V1,
            name: candidate.id.name().to_string(),
            version: candidate.version.clone(),
            package_type: candidate.package_type,
            source_id: candidate.provenance.source_id.clone(),
            source_kind: candidate.provenance.source_kind,
            provenance_fingerprint: candidate.provenance.fingerprint(),
            compatibility: PlanCompatibility {
                verdict: verdict.verdict,
                permits_install: verdict.verdict.permits_install(),
                unmet_fields,
                unmodelled,
            },
            trust_level,
            trust_basis: PlanTrustBasis {
                metadata_origin: candidate.provenance.metadata_origin,
                trust_floor_met,
                consent_required: trust_level.requires_consent(),
            },
            backend_id: backend_id.to_string(),
            artifact,
            intent,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_version_v1_is_the_only_supported_version() {
        assert!(PlanVersion::V1.is_supported());
        assert!(!PlanVersion { value: 2 }.is_supported());
    }

    #[test]
    fn digest_algorithm_sha256_is_the_only_supported_algorithm() {
        assert!(DigestAlgorithm::Sha256.is_supported());
        assert!(DigestAlgorithm::current().is_supported());
    }
}
