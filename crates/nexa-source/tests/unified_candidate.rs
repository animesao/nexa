//! The unified candidate: conversion, provenance, unknowns, and validation.
//!
//! Every test here is a real behavioural assertion on real code. None of them checks a string in a
//! document, and none of them needs a network, a package manager or a machine that is not the one
//! running the test.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use nexa_source::candidate::{
    MetadataOrigin, PackageMetadata, PackageType, Signature, SignatureKind, UnifiedCandidate,
};
use nexa_source::compatibility::{Compatibility, CompatibilityField, MachineContext, Verdict};
use nexa_source::identity::SourceKind;
use nexa_source::model::{Artifact, ArtifactFormat, Candidate, TrustLevel};
use nexa_source::validation::{self, ProblemKind};

// ---------------------------------------------------------------- fixtures

fn artefact(arch: &str, libc: Option<&str>, format: ArtifactFormat) -> Artifact {
    Artifact {
        file_name: "tool".to_string(),
        url: "https://example.org/tool".to_string(),
        sha256: Some(format!("sha256:{}", "a".repeat(64))),
        size: Some(1024),
        format,
        architecture: arch.to_string(),
        libc: libc.map(str::to_string),
    }
}

fn candidate(id: &str, arch: &str, trust: TrustLevel, artifact: Option<Artifact>) -> Candidate {
    Candidate {
        id: id.parse().expect("a valid identifier"),
        version: "1.0.0".to_string(),
        summary: "a tool".to_string(),
        architecture: arch.to_string(),
        trust,
        artifact,
        source_id: id.split(':').next().expect("a prefix").to_string(),
        channel: "stable".to_string(),
        warnings: Vec::new(),
    }
}

fn unified(id: &str, kind: SourceKind, artifact: Option<Artifact>) -> UnifiedCandidate {
    let source = candidate(
        id,
        "x86_64",
        if kind == SourceKind::Aur {
            TrustLevel::Untrusted
        } else {
            TrustLevel::OfficialTrusted
        },
        artifact,
    );
    UnifiedCandidate::from_source(&source, kind, MetadataOrigin::SourceApi)
}

fn machine() -> MachineContext {
    MachineContext {
        architecture: Some("x86_64".to_string()),
        operating_system: Some("linux".to_string()),
        distribution: Some("debian".to_string()),
        distribution_family: Some("debian".to_string()),
        libc: Some("glibc".to_string()),
        libc_version: Some("2.36".to_string()),
        managers: vec!["apt".to_string(), "nix".to_string()],
    }
}

// ---------------------------------------------------------------- identity

#[test]
fn conversion_preserves_the_identifier_exactly() {
    for id in [
        "nixpkgs:firefox",
        "aur:yay",
        "github:mozilla/firefox",
        "nexa:hello",
        "apt:firefox",
    ] {
        let kind = match id.split(':').next().unwrap() {
            "nixpkgs" => SourceKind::Nixpkgs,
            "aur" => SourceKind::Aur,
            "github" => SourceKind::Github,
            "nexa" => SourceKind::Nexa,
            _ => SourceKind::Native,
        };
        let source = candidate(id, "x86_64", TrustLevel::UserTrusted, None);
        let converted = UnifiedCandidate::from_source(&source, kind, MetadataOrigin::SourceApi);
        assert_eq!(
            converted.id.to_string(),
            id,
            "the identifier must survive conversion verbatim"
        );
        assert_eq!(converted.id.name(), source.id.name());
    }
}

#[test]
fn provenance_records_the_source_and_its_kind() {
    let converted = unified("nixpkgs:firefox", SourceKind::Nixpkgs, None);
    assert_eq!(converted.provenance.source_id, "nixpkgs");
    assert_eq!(converted.provenance.source_kind, SourceKind::Nixpkgs);
    assert_eq!(converted.provenance.source_package_id, "firefox");
    assert_eq!(
        converted.provenance.metadata_origin,
        MetadataOrigin::SourceApi
    );
    assert_eq!(converted.provenance.trust, TrustLevel::OfficialTrusted);
    // A non-catalogue source records no catalogue id, so "which catalogue" cannot be invented.
    assert!(converted.provenance.catalogue_id.is_none());
}

#[test]
fn a_catalogue_candidate_records_which_catalogue_answered() {
    let mut source = candidate("nexa:hello", "x86_64", TrustLevel::UserTrusted, None);
    source.source_id = "nexa-community".to_string();
    let converted =
        UnifiedCandidate::from_source(&source, SourceKind::Nexa, MetadataOrigin::CatalogueIndex);
    assert_eq!(
        converted.provenance.catalogue_id.as_deref(),
        Some("nexa-community")
    );
    assert_eq!(
        converted.provenance.metadata_origin,
        MetadataOrigin::CatalogueIndex
    );
}

#[test]
fn trust_is_copied_and_never_raised_by_conversion() {
    let source = candidate("aur:yay", "any", TrustLevel::Untrusted, None);
    let converted =
        UnifiedCandidate::from_source(&source, SourceKind::Aur, MetadataOrigin::SourceApi);
    assert_eq!(converted.provenance.trust, TrustLevel::Untrusted);
    assert!(
        converted.requires_consent(),
        "an AUR candidate always needs a flag (D-048)"
    );
}

#[test]
fn provenance_fingerprints_distinguish_two_catalogues_serving_one_name() {
    let mut first = candidate("nexa:foo", "x86_64", TrustLevel::OfficialTrusted, None);
    first.source_id = "nexa-official".to_string();
    let mut second = candidate("nexa:foo", "x86_64", TrustLevel::OfficialTrusted, None);
    second.source_id = "nexa-community".to_string();
    let one =
        UnifiedCandidate::from_source(&first, SourceKind::Nexa, MetadataOrigin::CatalogueIndex);
    let two =
        UnifiedCandidate::from_source(&second, SourceKind::Nexa, MetadataOrigin::CatalogueIndex);
    assert_eq!(one.id, two.id, "same identifier");
    assert_ne!(
        one.provenance.fingerprint(),
        two.provenance.fingerprint(),
        "different provenance, so they are different packages"
    );
}

// ---------------------------------------------------------------- package type

#[test]
fn each_source_kind_maps_to_the_mechanism_it_actually_has() {
    assert_eq!(
        PackageType::for_source(SourceKind::Nixpkgs),
        &[PackageType::Nix]
    );
    assert_eq!(
        PackageType::for_source(SourceKind::Native),
        &[PackageType::Native]
    );
    assert_eq!(
        PackageType::for_source(SourceKind::Aur),
        &[PackageType::SourceBuild]
    );
    assert_eq!(
        PackageType::for_source(SourceKind::Github),
        &[PackageType::Artifact]
    );
    // Flatpak and Snap have no adapter in this build, so they claim no type at all rather than
    // claiming one nothing can honour.
    assert!(PackageType::for_source(SourceKind::Flatpak).is_empty());
    assert!(PackageType::for_source(SourceKind::Snap).is_empty());
}

#[test]
fn a_nix_package_is_never_typed_as_a_native_package() {
    let converted = unified("nixpkgs:firefox", SourceKind::Nixpkgs, None);
    assert_eq!(converted.package_type, PackageType::Nix);
    assert_ne!(converted.package_type, PackageType::Native);
    assert!(converted.package_type.has_mechanism());
}

#[test]
fn a_catalogue_candidate_with_an_artifact_is_an_artifact() {
    let with_artifact = unified(
        "nexa:tool",
        SourceKind::Nexa,
        Some(artefact("x86_64", None, ArtifactFormat::AppImage)),
    );
    assert_eq!(with_artifact.package_type, PackageType::Artifact);
    let without = unified("nexa:tool", SourceKind::Nexa, None);
    assert_eq!(without.package_type, PackageType::Catalogue);
}

#[test]
fn an_unknown_source_kind_yields_unknown_type_rather_than_a_guess() {
    let converted = unified("flatpak:thing", SourceKind::Flatpak, None);
    assert_eq!(converted.package_type, PackageType::Unknown);
    assert!(!converted.package_type.has_mechanism());
}

// ---------------------------------------------------------------- metadata honesty

#[test]
fn missing_metadata_is_recorded_as_unknown_and_never_as_a_default() {
    let converted = unified("nixpkgs:firefox", SourceKind::Nixpkgs, None);
    assert!(
        converted.metadata.license.is_none(),
        "no licence was stated"
    );
    assert!(
        converted.metadata.dependencies.is_none(),
        "no dependency list was stated - this is not an empty list"
    );
    let unknown = converted.metadata.unknown_fields();
    for field in ["license", "dependencies", "homepage", "maintainer"] {
        assert!(unknown.contains(&field), "{field} should be unknown");
    }
    // The summary became the description; the checksum is absent because there is no artifact.
    assert_eq!(converted.metadata.description.as_deref(), Some("a tool"));
    assert!(converted.metadata.checksum.is_none());
}

#[test]
fn an_artifact_supplies_the_checksum_and_the_download_size() {
    let converted = unified(
        "github:owner/repo",
        SourceKind::Github,
        Some(artefact("x86_64", Some("glibc"), ArtifactFormat::AppImage)),
    );
    assert_eq!(
        converted.metadata.checksum.as_deref(),
        Some(format!("sha256:{}", "a".repeat(64)).as_str())
    );
    assert_eq!(converted.metadata.download_size, Some(1024));
    // Still unknown: an AppImage states nothing about a licence.
    assert!(converted.metadata.license.is_none());
}

#[test]
fn known_field_count_tracks_the_same_table_as_unknown_fields() {
    let empty = PackageMetadata::default();
    assert_eq!(empty.known_field_count(), 0);
    assert_eq!(empty.unknown_fields().len(), PackageMetadata::FIELD_COUNT);
    let partial = PackageMetadata {
        license: Some("MIT".to_string()),
        ..PackageMetadata::default()
    };
    assert_eq!(partial.known_field_count(), 1);
    assert_eq!(
        partial.unknown_fields().len(),
        PackageMetadata::FIELD_COUNT - 1
    );
}

#[test]
fn a_signature_is_recorded_without_raising_trust() {
    // The previous version of this test was weak: it asserted the trust level equalled what it
    // started as, without ever putting a signature where it mattered, and it never passed through
    // validation or ranking. This one begins from the lowest level and proves the two properties
    // that actually matter.
    let source = candidate("github:owner/repo", "x86_64", TrustLevel::Untrusted, None);
    let mut converted = UnifiedCandidate::from_source(
        &source,
        SourceKind::Github,
        MetadataOrigin::SourceApi,
    );
    assert_eq!(converted.provenance.trust, TrustLevel::Untrusted);

    converted.metadata.signature = Some(Signature {
        signer: "someone".to_string(),
        algorithm: "minisign".to_string(),
        kind: SignatureKind::Detached,
    });

    // 1. A signature does not raise the level, and the consent requirement it implies stays.
    assert_eq!(
        converted.provenance.trust,
        TrustLevel::Untrusted,
        "a signature is metadata; it is not evidence Nexa has checked"
    );
    assert!(
        converted.requires_consent(),
        "an untrusted candidate with a signature still needs a flag"
    );

    // 2. Validation does not read the signature to change trust either.
    let findings = validation::validate_trust(&converted);
    assert_eq!(
        findings.problems.len(),
        1,
        "the consent requirement survives a signature being present"
    );

    // 3. And it cannot rescue the candidate from the default trust floor during ranking.
    let result = nexa_source::resolve::rank(
        vec![converted],
        &machine(),
        &nexa_source::resolve::Policy::default(),
        &[],
    );
    assert!(
        result.accepted.is_empty(),
        "a signed but untrusted candidate is still refused by the floor"
    );
    assert!(
        result.rejected.iter().any(|rejected| matches!(
            rejected.reason,
            nexa_source::resolve::Rejection::ConsentRequired { .. }
        )),
        "refused for the same reason a signed-but-untrusted candidate always is"
    );
}

// ---------------------------------------------------------------- validation: identity

#[test]
fn a_clean_candidate_validates_with_no_identity_problem() {
    let converted = unified("nixpkgs:firefox", SourceKind::Nixpkgs, None);
    let findings = validation::validate_identity(&converted);
    assert!(
        findings.is_empty(),
        "unexpected problems: {:?}",
        findings.problems
    );
}

#[test]
fn a_candidate_whose_prefix_contradicts_its_source_is_refused() {
    // A GitHub identifier presented by the AUR adapter: the worst case, because an install would be
    // recorded against a source that never saw it.
    let source = candidate("github:owner/repo", "x86_64", TrustLevel::Unsigned, None);
    let converted =
        UnifiedCandidate::from_source(&source, SourceKind::Aur, MetadataOrigin::SourceApi);
    let findings = validation::validate_identity(&converted);
    assert!(findings.blocks_display(), "this must not be offered at all");
    assert!(findings.problems.iter().any(|problem| {
        problem.kind == ProblemKind::ProvenanceMismatch && problem.field.as_deref() == Some("id")
    }));
}

#[test]
fn a_source_may_not_claim_a_package_type_it_cannot_produce() {
    let mut converted = unified("nixpkgs:firefox", SourceKind::Nixpkgs, None);
    // Corrupt it the way a buggy adapter would.
    converted.package_type = PackageType::Native;
    let findings = validation::validate_identity(&converted);
    assert!(findings.blocks_display());
    assert!(
        findings
            .problems
            .iter()
            .any(|problem| problem.field.as_deref() == Some("package_type"))
    );
}

#[test]
fn a_candidate_naming_no_source_is_refused() {
    let mut converted = unified("nixpkgs:firefox", SourceKind::Nixpkgs, None);
    converted.provenance.source_id = String::new();
    let findings = validation::validate_identity(&converted);
    assert!(findings.blocks_display());
}

#[test]
fn a_catalogue_id_that_disagrees_with_the_source_id_is_a_contradiction() {
    let mut converted = unified("nexa:hello", SourceKind::Nexa, None);
    converted.provenance.source_id = "nexa-official".to_string();
    converted.provenance.catalogue_id = Some("nexa-community".to_string());
    let findings = validation::validate_identity(&converted);
    assert!(findings.problems.iter().any(|problem| {
        problem.kind == ProblemKind::Contradiction
            && problem.field.as_deref() == Some("catalogue_id")
    }));
}

// ---------------------------------------------------------------- validation: shape

#[test]
fn an_artifact_type_with_no_artifact_is_missing_data() {
    let mut converted = unified("github:owner/repo", SourceKind::Github, None);
    converted.package_type = PackageType::Artifact;
    let findings = validation::validate_shape(&converted);
    assert!(findings.blocks_install());
    assert!(
        findings
            .problems
            .iter()
            .any(|problem| problem.field.as_deref() == Some("artifact"))
    );
}

#[test]
fn a_malformed_digest_is_refused() {
    let mut artifact = artefact("x86_64", None, ArtifactFormat::AppImage);
    artifact.sha256 = Some("sha256:nothex".to_string());
    let converted = unified("github:owner/repo", SourceKind::Github, Some(artifact));
    let findings = validation::validate_shape(&converted);
    assert!(findings.blocks_install());
    assert!(
        findings
            .problems
            .iter()
            .any(|problem| problem.field.as_deref() == Some("artifact.sha256"))
    );
}

#[test]
fn a_plain_http_url_is_refused_because_a_digest_cannot_vouch_for_it() {
    let mut artifact = artefact("x86_64", None, ArtifactFormat::AppImage);
    artifact.url = "http://example.org/tool".to_string();
    let converted = unified("github:owner/repo", SourceKind::Github, Some(artifact));
    let findings = validation::validate_shape(&converted);
    assert!(findings.blocks_install());
    assert!(
        findings
            .problems
            .iter()
            .any(|problem| problem.field.as_deref() == Some("artifact.url"))
    );
}

#[test]
fn a_publisher_supplied_file_name_cannot_escape_its_directory() {
    for name in ["../../etc/passwd", "sub/dir/tool", ".."] {
        let mut artifact = artefact("x86_64", None, ArtifactFormat::AppImage);
        artifact.file_name = name.to_string();
        let converted = unified("github:owner/repo", SourceKind::Github, Some(artifact));
        let findings = validation::validate_shape(&converted);
        assert!(
            findings.blocks_install(),
            "`{name}` must be refused as a file name"
        );
    }
}

#[test]
fn an_empty_version_is_missing_data_for_every_type_but_a_catalogue() {
    let mut converted = unified("nixpkgs:firefox", SourceKind::Nixpkgs, None);
    converted.version = String::new();
    assert!(validation::validate_shape(&converted).blocks_install());

    let mut catalogue = unified("nexa:hello", SourceKind::Nexa, None);
    catalogue.version = String::new();
    assert!(
        !validation::validate_shape(&catalogue).blocks_install(),
        "a catalogue entry may be a moving target"
    );
}

#[test]
fn a_version_with_control_characters_is_refused() {
    let mut converted = unified("nixpkgs:firefox", SourceKind::Nixpkgs, None);
    converted.version = "1.0.0\n".to_string();
    assert!(validation::validate_shape(&converted).blocks_install());
}

#[test]
fn unknown_metadata_does_not_by_itself_make_a_candidate_invalid() {
    // The rule the brief asks for explicitly: unknown is allowed for search, and blocks later.
    let converted = unified("nixpkgs:firefox", SourceKind::Nixpkgs, None);
    let findings = validation::validate(&converted);
    assert!(
        !findings.blocks_install(),
        "a candidate with no licence is still a perfectly good package: {:?}",
        findings.problems
    );
    assert_eq!(converted.metadata.known_field_count(), 1);
}

// ---------------------------------------------------------------- validation: trust

#[test]
fn an_untrusted_source_produces_a_consent_requirement_not_an_error() {
    let converted = unified("aur:yay", SourceKind::Aur, None);
    let findings = validation::validate_trust(&converted);
    assert_eq!(findings.problems.len(), 1);
    assert_eq!(
        findings.problems.first().map(|problem| problem.kind),
        Some(ProblemKind::ConsentRequired)
    );
    assert!(
        !findings.blocks_install(),
        "consent is a decision for the user, not a defect"
    );
}

#[test]
fn a_trusted_source_needs_no_consent() {
    let converted = unified("nixpkgs:firefox", SourceKind::Nixpkgs, None);
    assert!(validation::validate_trust(&converted).is_empty());
}

// ---------------------------------------------------------------- compatibility

fn artifact_candidate(arch: &str, libc: Option<&str>, format: ArtifactFormat) -> UnifiedCandidate {
    unified(
        "github:owner/repo",
        SourceKind::Github,
        Some(artefact(arch, libc, format)),
    )
}

#[test]
fn a_matching_architecture_is_compatible() {
    let converted = artifact_candidate("x86_64", None, ArtifactFormat::AppImage);
    let evaluated = converted.compatibility.evaluate(&machine());
    assert_eq!(evaluated.verdict, Verdict::Compatible);
    assert!(evaluated.verdict.permits_install());
}

#[test]
fn a_different_architecture_is_incompatible_and_not_overridable() {
    let converted = artifact_candidate("aarch64", None, ArtifactFormat::AppImage);
    let evaluated = converted.compatibility.evaluate(&machine());
    assert_eq!(evaluated.verdict, Verdict::Incompatible);
    assert!(!evaluated.verdict.permits_install());
    assert!(
        !evaluated.verdict.is_overridable(),
        "no flag makes an aarch64 binary run on x86_64"
    );
}

#[test]
fn amd64_and_x86_64_are_the_same_architecture() {
    let converted = artifact_candidate("amd64", None, ArtifactFormat::AppImage);
    assert_eq!(
        converted.compatibility.evaluate(&machine()).verdict,
        Verdict::Compatible
    );
}

#[test]
fn an_unknown_architecture_is_not_assumed_compatible() {
    // The failure this whole module exists to prevent. The fixture must state `unknown`: a
    // candidate with `architecture: "any"` has made a real claim ("I work anywhere") and is
    // correctly compatible, which is a different case and is tested separately below.
    let mut source = candidate("nexa:silent", "unknown", TrustLevel::UserTrusted, None);
    source.source_id = "nexa-mine".to_string();
    let converted =
        UnifiedCandidate::from_source(&source, SourceKind::Nexa, MetadataOrigin::SourceApi);
    let evaluated = converted.compatibility.evaluate(&machine());
    assert_ne!(
        evaluated.verdict,
        Verdict::Compatible,
        "a candidate that states nothing must not be called compatible"
    );
    assert_eq!(evaluated.verdict, Verdict::Unknown);
}

#[test]
fn architecture_any_is_a_claim_and_is_therefore_compatible() {
    // The other half of the rule above, asserted so the distinction cannot quietly collapse: a
    // Nix or AUR candidate says `any` because a derivation or a recipe is architecture-neutral,
    // and that is a confirmed check rather than a missing one.
    let converted = unified("nixpkgs:firefox", SourceKind::Nixpkgs, None);
    let evaluated = converted.compatibility.evaluate(&machine());
    assert_eq!(evaluated.verdict, Verdict::Compatible);
    assert!(evaluated.verdict.permits_install());
}

#[test]
fn compatibility_against_an_undetected_machine_is_never_compatible() {
    let converted = artifact_candidate("x86_64", None, ArtifactFormat::AppImage);
    let evaluated = converted
        .compatibility
        .evaluate(&MachineContext::undetected());
    assert_ne!(evaluated.verdict, Verdict::Compatible);
    assert_eq!(evaluated.verdict, Verdict::NeedsValidation);
}

#[test]
fn a_mismatched_libc_is_incompatible() {
    let converted = artifact_candidate("x86_64", Some("musl"), ArtifactFormat::AppImage);
    let evaluated = converted.compatibility.evaluate(&machine());
    assert_eq!(evaluated.verdict, Verdict::Incompatible);
    let rejected = evaluated
        .unmet()
        .iter()
        .any(|check| check.field == CompatibilityField::Libc);
    assert!(rejected, "the libc field must be named");
}

#[test]
fn a_glibc_floor_newer_than_the_machine_is_incompatible() {
    let mut converted = artifact_candidate("x86_64", None, ArtifactFormat::AppImage);
    let mut evaluated = converted.compatibility.clone();
    evaluated
        .checks
        .push(nexa_source::compatibility::Check::unverifiable(
            CompatibilityField::GlibcMinimum,
            "2.39",
            None,
        ));
    converted.compatibility = evaluated;
    let result = converted.compatibility.evaluate(&machine());
    assert_eq!(result.verdict, Verdict::Incompatible);
}

#[test]
fn a_glibc_floor_the_machine_meets_is_compatible() {
    let mut converted = artifact_candidate("x86_64", None, ArtifactFormat::AppImage);
    converted
        .compatibility
        .checks
        .push(nexa_source::compatibility::Check::unverifiable(
            CompatibilityField::GlibcMinimum,
            "2.31",
            None,
        ));
    assert_eq!(
        converted.compatibility.evaluate(&machine()).verdict,
        Verdict::Compatible
    );
}

#[test]
fn a_deb_requires_apt_and_says_so_when_it_is_absent() {
    let converted = artifact_candidate("x86_64", None, ArtifactFormat::Deb);
    let mut without_apt = machine();
    without_apt.managers = vec!["dnf".to_string()];
    let evaluated = converted.compatibility.evaluate(&without_apt);
    assert_eq!(evaluated.verdict, Verdict::Incompatible);
    assert!(
        evaluated
            .unmet()
            .iter()
            .any(|check| check.field == CompatibilityField::PackageManager)
    );
    // With apt present it is fine.
    assert_eq!(
        converted.compatibility.evaluate(&machine()).verdict,
        Verdict::Compatible
    );
}

#[test]
fn an_unmodelled_requirement_forces_needs_validation() {
    let mut converted = artifact_candidate("x86_64", None, ArtifactFormat::AppImage);
    converted
        .compatibility
        .unmodelled
        .push("needs systemd >= 250".to_string());
    let evaluated = converted.compatibility.evaluate(&machine());
    assert_eq!(
        evaluated.verdict,
        Verdict::NeedsValidation,
        "a requirement Nexa cannot evaluate must not be ignored"
    );
}

#[test]
fn zero_checks_is_unknown_rather_than_vacuously_compatible() {
    let empty = Compatibility {
        verdict: Verdict::Compatible,
        checks: Vec::new(),
        unmodelled: Vec::new(),
    };
    let evaluated = empty.evaluate(&machine());
    assert_eq!(
        evaluated.verdict,
        Verdict::Unknown,
        "nothing confirmed is not the same as everything confirmed"
    );
}

#[test]
fn an_incompatible_check_outranks_every_other_verdict() {
    // A candidate with one violated and several unstated requirements is incompatible, not unknown.
    let converted = artifact_candidate("aarch64", Some("glibc"), ArtifactFormat::AppImage);
    let evaluated = converted.compatibility.evaluate(&machine());
    assert_eq!(evaluated.verdict, Verdict::Incompatible);
}
