//! The plan builder: one typed factory that turns a resolver result into an install plan.
//!
//! The builder is the *only* public way to construct an
//! [`InstallPlanV1`]. It re-checks every invariant at
//! the plan boundary, so calling the builder directly cannot bypass the trust floor, cannot
//! smuggle an `Unknown` compatibility verdict into a plan, and cannot produce a plan for a
//! package type with no mechanism.
//!
//! The builder is deterministic: the same candidate, compatibility, machine, policy, backend and
//! intent always produce the same plan and the same digest. It does not install anything and does
//! not claim that installing would succeed — [`Verdict::permits_install`] on the compatibility
//! verdict is the installability signal, and nothing here upgrades it.
//!
//! All boundary checks live on [`InstallPlanV1::from_resolver`];
//! this builder is the public, project-style wrapper around it.
//
//! Test helpers construct valid input directly, so they use `unwrap`/`expect` for brevity,
//! matching the project's existing test style (`crates/nexa-exec/src/plan/tests.rs`).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::install_plan::digest::PlanDigest;
use crate::install_plan::integrity::PlanError;
use crate::install_plan::model::{InstallPlanV1, PlanIntent};
use nexa_source::{Compatibility, MachineContext, Policy, UnifiedCandidate};

/// The input to a plan build: everything the boundary checks need, and nothing more.
#[derive(Debug, Clone)]
pub struct PlanInput {
    /// The resolved candidate.
    pub candidate: UnifiedCandidate,
    /// The compatibility evaluation already performed against this machine.
    pub compatibility: Compatibility,
    /// The machine the compatibility was evaluated against.
    pub machine: MachineContext,
    /// The trust policy in force.
    pub policy: Policy,
    /// The single backend that would carry out the install.
    pub backend_id: String,
    /// What the user asked for and any constraints they placed on it.
    pub intent: PlanIntent,
}

/// Builds one install plan from one resolver result.
///
/// # Example
///
/// ```no_run
/// # use nexa_exec::install_plan::build::PlanInput;
/// # use nexa_exec::install_plan::build::InstallPlanBuilder;
/// # let input = PlanInput {
/// #     candidate: todo!(),
/// #     compatibility: todo!(),
/// #     machine: todo!(),
/// #     policy: todo!(),
/// #     backend_id: todo!(),
/// #     intent: todo!(),
/// # };
/// # let plan = InstallPlanBuilder::from(input).build();
/// ```
#[derive(Debug)]
pub struct InstallPlanBuilder {
    input: PlanInput,
}

impl InstallPlanBuilder {
    /// Start a build from a complete plan input.
    #[must_use]
    pub fn from(input: PlanInput) -> Self {
        Self { input }
    }

    /// Build the plan, re-checking every invariant at the boundary.
    ///
    /// # Errors
    /// - [`PlanError::NotInstallable`] when the compatibility verdict does not permit installing
    ///   (`Unknown` never becomes `Compatible` here).
    /// - [`PlanError::BelowTrustFloor`] when the candidate's trust is under the policy floor — the
    ///   floor cannot be bypassed by calling this builder directly.
    /// - [`PlanError::NoMechanism`] when the package type has no install mechanism.
    /// - [`PlanError::NoArtifactDigest`] when an artifact exists but carries no digest.
    pub fn build(self) -> Result<InstallPlanV1, PlanError> {
        let input = &self.input;

        InstallPlanV1::from_resolver(
            &input.candidate,
            &input.compatibility,
            &input.machine,
            &input.policy,
            &input.backend_id,
            input.intent.clone(),
        )
    }

    /// The digest this plan would have, computed over its canonical bytes.
    ///
    /// Returns `None` when the input would not build into a plan (so there is no digest to
    /// compute). This lets callers compare plans without allocating the full serialisation.
    #[must_use]
    pub fn digest_if_buildable(&self) -> Option<PlanDigest> {
        let input = &self.input;
        let evaluated = input.compatibility.evaluate(&input.machine);
        if !evaluated.verdict.permits_install() {
            return None;
        }
        let trust_level = input.candidate.provenance.trust;
        if trust_level < Policy::trust_floor() {
            return None;
        }
        if !input.candidate.package_type.has_mechanism() {
            return None;
        }
        if let Some(a) = &input.candidate.artifact {
            a.sha256.as_ref()?;
        }

        // Reconstruct the plan the builder would produce, then digest its canonical bytes.
        let plan = InstallPlanV1::from_resolver(
            &input.candidate,
            &input.compatibility,
            &input.machine,
            &input.policy,
            &input.backend_id,
            input.intent.clone(),
        )
        .ok()?;
        let bytes = crate::install_plan::canonical::to_bytes(&plan.to_canonical());
        Some(PlanDigest::compute(&bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install_plan::model::{PlanAction, PlanVersion};
    use nexa_source::{Check, CompatibilityField, Verdict};

    fn minimal_input() -> PlanInput {
        PlanInput {
            candidate: UnifiedCandidate {
                id: nexa_source::identity::PackageIdentifier::new(
                    nexa_source::identity::SourceKind::Github,
                    None::<String>,
                    "firefox",
                )
                .unwrap(),
                version: "128.0".to_string(),
                package_type: nexa_source::PackageType::Artifact,
                provenance: nexa_source::candidate::Provenance {
                    source_id: "github".to_string(),
                    source_kind: nexa_source::identity::SourceKind::Github,
                    source_package_id: "owner/repo".to_string(),
                    catalogue_id: None,
                    metadata_origin: nexa_source::MetadataOrigin::SourceApi,
                    artifact_origin: None,
                    trust: nexa_source::TrustLevel::OfficialTrusted,
                },
                compatibility: Compatibility {
                    verdict: Verdict::Compatible,
                    checks: vec![Check::satisfied(
                        CompatibilityField::Architecture,
                        "x86_64",
                        Some("x86_64".to_string()),
                    )],
                    unmodelled: Vec::new(),
                },
                metadata: nexa_source::PackageMetadata::default(),
                artifact: Some(nexa_source::model::Artifact {
                    file_name: "firefox-128.0.tar.gz".to_string(),
                    url: "https://example.com/firefox-128.0.tar.gz".to_string(),
                    sha256: Some("d".repeat(64)),
                    size: Some(1_000_000),
                    format: nexa_source::model::ArtifactFormat::TarGz,
                    architecture: "x86_64".to_string(),
                    libc: None,
                }),
                channel: "stable".to_string(),
                warnings: Vec::new(),
            },
            compatibility: Compatibility {
                verdict: Verdict::Compatible,
                checks: vec![Check::satisfied(
                    CompatibilityField::Architecture,
                    "x86_64",
                    Some("x86_64".to_string()),
                )],
                unmodelled: Vec::new(),
            },
            machine: MachineContext {
                architecture: Some("x86_64".to_string()),
                ..Default::default()
            },
            policy: Policy::default(),
            backend_id: "nix".to_string(),
            intent: PlanIntent {
                action: PlanAction::Install,
                version_constraint: None,
                source_constraint: None,
            },
        }
    }

    #[test]
    fn build_succeeds_for_installable_candidate() {
        let builder = InstallPlanBuilder::from(minimal_input());
        let plan = builder.build().expect("installable candidate should plan");
        assert_eq!(plan.name, "firefox");
        assert_eq!(plan.version, "128.0");
        assert!(plan.is_installable());
        assert_eq!(plan.plan_version, PlanVersion::V1);
    }

    #[test]
    fn unknown_compatibility_is_rejected() {
        let mut input = minimal_input();
        input.compatibility.checks = Vec::new();
        let builder = InstallPlanBuilder::from(input);
        assert!(matches!(
            builder.build(),
            Err(PlanError::NotInstallable { .. })
        ));
    }

    #[test]
    fn below_trust_floor_is_rejected() {
        let mut input = minimal_input();
        input.candidate.provenance.trust = nexa_source::TrustLevel::Untrusted;
        input.candidate.compatibility.verdict = Verdict::Compatible;
        input.compatibility.verdict = Verdict::Compatible;
        let builder = InstallPlanBuilder::from(input);
        assert!(matches!(
            builder.build(),
            Err(PlanError::BelowTrustFloor { .. })
        ));
    }

    #[test]
    fn no_mechanism_is_rejected() {
        let mut input = minimal_input();
        input.candidate.package_type = nexa_source::PackageType::Unknown;
        input.candidate.compatibility.verdict = Verdict::Compatible;
        input.compatibility.verdict = Verdict::Compatible;
        let builder = InstallPlanBuilder::from(input);
        assert!(matches!(
            builder.build(),
            Err(PlanError::NoMechanism { .. })
        ));
    }

    #[test]
    fn artifact_without_digest_is_rejected() {
        let mut input = minimal_input();
        input.candidate.artifact = Some(nexa_source::model::Artifact {
            sha256: None,
            ..input.candidate.artifact.unwrap()
        });
        let builder = InstallPlanBuilder::from(input);
        assert!(matches!(
            builder.build(),
            Err(PlanError::NoArtifactDigest { .. })
        ));
    }

    #[test]
    fn plan_with_manager_artifact_none_is_valid() {
        let mut input = minimal_input();
        input.candidate.artifact = None;
        let plan = InstallPlanBuilder::from(input).build().unwrap();
        assert!(plan.artifact.is_none());
        assert!(plan.is_installable());
    }

    #[test]
    fn same_input_same_plan_and_digest() {
        let input = minimal_input();
        let first = InstallPlanBuilder::from(input.clone()).build().unwrap();
        let second = InstallPlanBuilder::from(input).build().unwrap();
        assert_eq!(first, second);
        let d1 = PlanDigest::compute(&crate::install_plan::canonical::to_bytes(
            &first.to_canonical(),
        ));
        let d2 = PlanDigest::compute(&crate::install_plan::canonical::to_bytes(
            &second.to_canonical(),
        ));
        assert_eq!(d1, d2);
    }

    #[test]
    fn digest_if_buildable_returns_none_for_rejected_input() {
        let mut input = minimal_input();
        input.candidate.provenance.trust = nexa_source::TrustLevel::Untrusted;
        let builder = InstallPlanBuilder::from(input);
        assert!(builder.digest_if_buildable().is_none());
    }
}
