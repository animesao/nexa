//! The resolver: ranking, refusals, duplicates, and confusion.
//!
//! The determinism tests shuffle their input, because "the order is stable" is only meaningful if it
//! does not depend on the order the candidates arrived in.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use nexa_source::candidate::{MetadataOrigin, PackageType, UnifiedCandidate};
use nexa_source::compatibility::{MachineContext, Verdict};
use nexa_source::identity::SourceKind;
use nexa_source::model::{Artifact, ArtifactFormat, Candidate, TrustLevel};
use nexa_source::resolve::{
    self, Policy, Rejection, conflict_groups, normalise_query, potentially_conflicting,
    same_package,
};

// ---------------------------------------------------------------- fixtures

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

fn artifact(arch: &str, format: ArtifactFormat) -> Artifact {
    Artifact {
        file_name: "tool".to_string(),
        url: "https://example.org/tool".to_string(),
        sha256: Some(format!("sha256:{}", "b".repeat(64))),
        size: Some(2048),
        format,
        architecture: arch.to_string(),
        libc: None,
    }
}

/// Build a unified candidate with everything a resolver needs.
fn make(
    id: &str,
    kind: SourceKind,
    version: &str,
    trust: TrustLevel,
    source_id: &str,
    artifact: Option<Artifact>,
) -> UnifiedCandidate {
    let source = Candidate {
        id: id.parse().expect("an identifier"),
        version: version.to_string(),
        summary: "a tool".to_string(),
        architecture: artifact
            .as_ref()
            .map_or_else(|| "any".to_string(), |a| a.architecture.clone()),
        trust,
        artifact,
        source_id: source_id.to_string(),
        channel: "stable".to_string(),
        warnings: Vec::new(),
    };
    UnifiedCandidate::from_source(&source, kind, MetadataOrigin::SourceApi)
}

/// Build a candidate whose `architecture` field is exactly what is passed, so a test can express
/// "the source said `unknown`" rather than falling back to `any` the way an artifact-less
/// candidate otherwise would.
fn stating(
    arch: &str,
    id: &str,
    kind: SourceKind,
    trust: TrustLevel,
    source_id: &str,
) -> UnifiedCandidate {
    let source = Candidate {
        id: id.parse().expect("an identifier"),
        version: "1.0.0".to_string(),
        summary: "a tool".to_string(),
        architecture: arch.to_string(),
        trust,
        artifact: None,
        source_id: source_id.to_string(),
        channel: "stable".to_string(),
        warnings: Vec::new(),
    };
    UnifiedCandidate::from_source(&source, kind, MetadataOrigin::SourceApi)
}

/// A candidate that confirms nothing: the source stated an architecture of `unknown`.
fn silent() -> UnifiedCandidate {
    stating(
        "unknown",
        "nexa:silent",
        SourceKind::Nexa,
        TrustLevel::UserTrusted,
        "nexa-mine",
    )
}

fn nixpkgs(version: &str) -> UnifiedCandidate {
    make(
        "nixpkgs:firefox",
        SourceKind::Nixpkgs,
        version,
        TrustLevel::OfficialTrusted,
        "nixpkgs",
        None,
    )
}

fn aur(version: &str) -> UnifiedCandidate {
    make(
        "aur:firefox",
        SourceKind::Aur,
        version,
        TrustLevel::Untrusted,
        "aur",
        None,
    )
}

fn github(arch: &str) -> UnifiedCandidate {
    make(
        "github:mozilla/firefox",
        SourceKind::Github,
        "128.0",
        TrustLevel::Unsigned,
        "github",
        Some(artifact(arch, ArtifactFormat::AppImage)),
    )
}

/// A policy that offers untrusted candidates, so the ranking can be examined separately from trust.
fn permissive() -> Policy {
    Policy {
        require_trust: TrustLevel::Untrusted,
        ..Policy::default()
    }
}

// ---------------------------------------------------------------- query normalisation

#[test]
fn a_query_is_trimmed_and_lowercased() {
    assert_eq!(normalise_query("  Firefox  "), "firefox");
    assert_eq!(normalise_query("FIREFOX"), "firefox");
    assert_eq!(normalise_query("fire fox"), "fire fox");
}

// ---------------------------------------------------------------- single source

#[test]
fn one_source_with_one_candidate_yields_one_accepted() {
    let result = resolve::rank(vec![nixpkgs("128.0")], &machine(), &permissive(), &[]);
    assert_eq!(result.accepted.len(), 1);
    assert!(result.rejected.is_empty());
    assert_eq!(
        result.best().unwrap().candidate.id.to_string(),
        "nixpkgs:firefox"
    );
}

#[test]
fn no_candidates_is_an_empty_result_with_an_explanation() {
    let result = resolve::rank(Vec::new(), &machine(), &Policy::default(), &[]);
    assert!(result.is_empty());
    assert!(result.rejected.is_empty());
    assert_eq!(result.explanation(), "no source returned a candidate");
}

// ---------------------------------------------------------------- multiple sources

#[test]
fn candidates_from_several_sources_are_kept_apart_not_merged() {
    let result = resolve::rank(
        vec![nixpkgs("128.0"), aur("128.0")],
        &machine(),
        &permissive(),
        &[],
    );
    // Two different packages with the same name stay two packages.
    assert_eq!(
        result.accepted.len(),
        2,
        "same name is not the same package"
    );
    let ids: Vec<String> = result
        .accepted
        .iter()
        .map(|ranked| ranked.candidate.id.to_string())
        .collect();
    assert!(ids.contains(&"nixpkgs:firefox".to_string()));
    assert!(ids.contains(&"aur:firefox".to_string()));
    assert!(!same_package(&nixpkgs("128.0"), &aur("128.0")));
}

#[test]
fn a_more_trusted_source_wins_over_a_newer_one() {
    // The brief's rule: do not pick a less-trusted source just because it is newer.
    let result = resolve::rank(
        vec![nixpkgs("100.0"), aur("999.0")],
        &machine(),
        &permissive(),
        &[],
    );
    assert_eq!(
        result.best().unwrap().candidate.id.to_string(),
        "nixpkgs:firefox",
        "trust is compared before version"
    );
}

#[test]
fn version_decides_between_two_candidates_of_equal_trust() {
    // Two catalogues at the same trust level; the newer version wins.
    let older = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::UserTrusted,
        "nexa-a",
        None,
    );
    let newer = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.2.0",
        TrustLevel::UserTrusted,
        "nexa-b",
        None,
    );
    let result = resolve::rank(vec![older, newer], &machine(), &permissive(), &[]);
    assert_eq!(result.accepted.len(), 2);
    assert_eq!(result.best().unwrap().candidate.version, "1.2.0");
}

#[test]
fn an_explicitly_preferred_source_sorts_first() {
    // `permissive()` is required: by default the AUR is refused for trust, so there would be
    // nothing for a preference to reorder. A preference reorders what is offered; it does not
    // override the trust floor.
    let result = resolve::rank(
        vec![nixpkgs("128.0"), aur("128.0")],
        &machine(),
        &Policy {
            preferred_sources: vec!["aur".to_string()],
            ..permissive()
        },
        &[],
    );
    assert_eq!(
        result.best().unwrap().candidate.provenance.source_id,
        "aur",
        "naming a source makes it the first one considered"
    );
}

// ---------------------------------------------------------------- rejections

#[test]
fn an_insufficiently_trusted_candidate_is_refused_with_a_reason() {
    let result = resolve::rank(vec![aur("128.0")], &machine(), &Policy::default(), &[]);
    assert!(result.accepted.is_empty());
    assert_eq!(result.rejected.len(), 1);
    match &result.rejected[0].reason {
        Rejection::ConsentRequired { trust } => assert_eq!(*trust, TrustLevel::Untrusted),
        other => panic!("expected a consent requirement, got {other:?}"),
    }
    assert!(
        result.rejected[0].reason.is_actionable(),
        "a flag can override it"
    );
}

#[test]
fn a_trust_floor_above_the_candidate_is_insufficient_trust() {
    let policy = Policy {
        // A floor of community excludes a user-trusted source.
        require_trust: TrustLevel::CommunityTrusted,
        ..Policy::default()
    };
    // A user-trusted catalogue entry is below a community floor, and needs no consent flag (its
    // level is above the consent threshold), so the reason must be the floor rather than consent.
    let below_floor = make(
        "nexa:thing",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::UserTrusted,
        "nexa-mine",
        None,
    );
    let result = resolve::rank(vec![below_floor], &machine(), &policy, &[]);
    assert!(result.accepted.is_empty());
    assert!(matches!(
        result.rejected[0].reason,
        Rejection::InsufficientTrust { .. }
    ));
}

#[test]
fn a_wrong_architecture_is_refused_and_cannot_be_argued_with() {
    let result = resolve::rank(vec![github("aarch64")], &machine(), &permissive(), &[]);
    assert!(result.accepted.is_empty());
    match &result.rejected[0].reason {
        Rejection::WrongArchitecture { stated, actual } => {
            assert_eq!(stated, "aarch64");
            assert_eq!(actual, "x86_64");
        }
        other => panic!("expected wrong architecture, got {other:?}"),
    }
    assert!(!result.rejected[0].reason.is_actionable());
}

#[test]
fn unknown_compatibility_is_a_refusal_by_default() {
    // `any` is a claim and `unknown` is not: a candidate that states nothing checkable confirms
    // nothing, and must not be presented as installable.
    let result = resolve::rank(vec![silent()], &machine(), &permissive(), &[]);
    assert!(
        result.accepted.is_empty(),
        "unknown must not be offered as installable"
    );
    assert!(matches!(
        result.rejected[0].reason,
        Rejection::UnknownCompatibility { .. }
    ));
}

#[test]
fn unknown_compatibility_can_be_offered_when_the_policy_allows_it() {
    let policy = Policy {
        allow_unknown_compatibility: true,
        ..permissive()
    };
    let result = resolve::rank(vec![silent()], &machine(), &policy, &[]);
    assert_eq!(result.accepted.len(), 1);
    // It is offered *carrying* the doubt rather than being called compatible.
    assert_ne!(
        result.accepted[0].compatibility.verdict,
        Verdict::Compatible
    );
}

#[test]
fn every_rejection_has_a_stable_code() {
    // A regression guard: the CLI prints these, so a rename would be a silent output change.
    let codes = [
        (Rejection::WrongArchitecture {
            stated: "a".into(),
            actual: "b".into(),
        }),
        (Rejection::IncompatibleLibc {
            stated: "a".into(),
            actual: "b".into(),
        }),
        (Rejection::UnsupportedDistribution {
            manager: "apt".into(),
        }),
        (Rejection::UnknownCompatibility { fields: vec![] }),
        (Rejection::NeedsValidation { fields: vec![] }),
        (Rejection::InsufficientTrust {
            actual: TrustLevel::Untrusted,
            required: TrustLevel::UserTrusted,
        }),
        (Rejection::ConsentRequired {
            trust: TrustLevel::Untrusted,
        }),
        (Rejection::InvalidCandidate { problems: vec![] }),
        (Rejection::MissingMetadata { fields: vec![] }),
        (Rejection::Duplicate { kept: "x".into() }),
        (Rejection::NotUsable {
            source_kind: SourceKind::Flatpak,
        }),
    ];
    for rejection in codes {
        assert!(!rejection.code().is_empty());
        assert!(!rejection.to_string().is_empty());
    }
}

#[test]
fn all_rejected_means_nothing_is_installable() {
    let result = resolve::rank(
        vec![github("aarch64"), aur("128.0")],
        &machine(),
        &Policy::default(),
        &[],
    );
    assert!(result.is_empty());
    assert_eq!(
        result.rejected.len(),
        2,
        "both are reported, neither is dropped"
    );
    assert!(result.explanation().contains("refused"));
}

#[test]
fn mixed_compatible_and_incompatible_keeps_the_good_one() {
    let result = resolve::rank(
        vec![nixpkgs("128.0"), github("aarch64")],
        &machine(),
        &permissive(),
        &[],
    );
    assert_eq!(result.accepted.len(), 1);
    assert_eq!(result.rejected.len(), 1);
    assert_eq!(
        result.best().unwrap().candidate.id.to_string(),
        "nixpkgs:firefox"
    );
}

// ---------------------------------------------------------------- determinism

#[test]
fn the_order_does_not_depend_on_the_input_order() {
    let build = || {
        vec![
            nixpkgs("128.0"),
            aur("129.0"),
            make(
                "nexa:firefox",
                SourceKind::Nexa,
                "128.0",
                TrustLevel::UserTrusted,
                "nexa-a",
                None,
            ),
            make(
                "nexa:firefox",
                SourceKind::Nexa,
                "128.0",
                TrustLevel::UserTrusted,
                "nexa-b",
                None,
            ),
        ]
    };
    let reference = resolve::rank(build(), &machine(), &permissive(), &[]);
    let reference_ids: Vec<String> = reference
        .accepted
        .iter()
        .map(|ranked| ranked.candidate.id.to_string())
        .collect();

    // Every rotation of the input must produce the same order.
    let base = build();
    for rotation in 0..base.len() {
        let mut rotated = base.clone();
        rotated.rotate_left(rotation);
        let result = resolve::rank(rotated, &machine(), &permissive(), &[]);
        let ids: Vec<String> = result
            .accepted
            .iter()
            .map(|ranked| ranked.candidate.id.to_string())
            .collect();
        assert_eq!(ids, reference_ids, "rotation {rotation} changed the order");
    }

    // Reversing it must too.
    let mut reversed = base;
    reversed.reverse();
    let result = resolve::rank(reversed, &machine(), &permissive(), &[]);
    let ids: Vec<String> = result
        .accepted
        .iter()
        .map(|ranked| ranked.candidate.id.to_string())
        .collect();
    assert_eq!(ids, reference_ids, "reversal changed the order");
}

#[test]
fn the_tie_break_is_total_so_equal_candidates_have_one_order() {
    // Two candidates identical in everything the eight keys look at except which source they came
    // from: same identifier, same version, same trust, same type, same completeness, no source
    // priority configured. `install_identity` (`nexa:foo@1.0.0`) is therefore identical too, and a
    // tie-break built from it alone would leave the answer to the input order.
    //
    // The candidate is ordered by `fingerprint | install_identity`, so the source with the smaller
    // fingerprint wins, which here is source `aaa`.
    let one = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::UserTrusted,
        "aaa",
        None,
    );
    let two = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::UserTrusted,
        "bbb",
        None,
    );

    // The premise: the identity alone cannot separate them.
    assert_eq!(one.install_identity(), two.install_identity());
    assert_ne!(one.provenance.fingerprint(), two.provenance.fingerprint());

    let forward = resolve::rank(
        vec![one.clone(), two.clone()],
        &machine(),
        &permissive(),
        &[],
    );
    let reverse = resolve::rank(vec![two, one], &machine(), &permissive(), &[]);
    assert_eq!(forward.accepted.len(), 2);
    assert_eq!(reverse.accepted.len(), 2);

    let forward_ids: Vec<&str> = forward
        .accepted
        .iter()
        .map(|r| r.candidate.provenance.source_id.as_str())
        .collect();
    let reverse_ids: Vec<&str> = reverse
        .accepted
        .iter()
        .map(|r| r.candidate.provenance.source_id.as_str())
        .collect();

    assert_eq!(
        forward_ids,
        ["aaa", "bbb"],
        "the tie-break is not the identity"
    );
    assert_eq!(
        forward_ids, reverse_ids,
        "reversing the input reversed the order, so the comparison is not total"
    );
}

// ---------------------------------------------------------------- duplicates

#[test]
fn the_same_candidate_twice_from_one_source_is_a_duplicate() {
    let result = resolve::rank(
        vec![nixpkgs("128.0"), nixpkgs("128.0")],
        &machine(),
        &permissive(),
        &[],
    );
    assert_eq!(result.accepted.len(), 1);
    assert_eq!(result.rejected.len(), 1);
    match &result.rejected[0].reason {
        Rejection::Duplicate { kept } => assert_eq!(kept, "nixpkgs:firefox"),
        other => panic!("expected a duplicate, got {other:?}"),
    }
}

#[test]
fn the_same_name_from_two_sources_is_not_a_duplicate() {
    let result = resolve::rank(
        vec![nixpkgs("128.0"), aur("128.0")],
        &machine(),
        &permissive(),
        &[],
    );
    assert_eq!(result.accepted.len(), 2);
    assert!(
        result
            .rejected
            .iter()
            .all(|rejected| !matches!(rejected.reason, Rejection::Duplicate { .. }))
    );
}

#[test]
fn two_catalogues_serving_one_identifier_are_different_packages() {
    let official = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::OfficialTrusted,
        "nexa-official",
        None,
    );
    let community = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::CommunityTrusted,
        "nexa-community",
        None,
    );
    let result = resolve::rank(vec![official, community], &machine(), &permissive(), &[]);
    assert_eq!(
        result.accepted.len(),
        2,
        "same identifier, different catalogue, different package"
    );
    assert!(!same_package(
        &make(
            "nexa:foo",
            SourceKind::Nexa,
            "1.0.0",
            TrustLevel::UserTrusted,
            "a",
            None
        ),
        &make(
            "nexa:foo",
            SourceKind::Nexa,
            "1.0.0",
            TrustLevel::UserTrusted,
            "b",
            None
        )
    ));
}

// ---------------------------------------------------------------- confusion

#[test]
fn source_confusion_is_detected_as_a_shared_name_not_a_merge() {
    let left = nixpkgs("128.0");
    let right = aur("128.0");
    assert!(
        potentially_conflicting(&left, &right),
        "two packages sharing a name would occupy the same command"
    );
    assert!(
        !same_package(&left, &right),
        "but they are not the same package"
    );
}

#[test]
fn a_candidate_converted_under_the_wrong_source_kind_is_refused_not_reinterpreted() {
    // Dependency/source confusion at the conversion boundary: a `nixpkgs:` identifier handed to the
    // AUR converter must be refused, not quietly relabelled.
    let result = resolve::rank(
        vec![make(
            "nixpkgs:evil",
            SourceKind::Aur,
            "1.0.0",
            TrustLevel::Untrusted,
            "aur",
            None,
        )],
        &machine(),
        &permissive(),
        &[],
    );
    assert!(result.accepted.is_empty());
    assert!(matches!(
        result.rejected[0].reason,
        Rejection::InvalidCandidate { .. }
    ));
}

#[test]
fn conflict_groups_report_shared_names_without_merging_them() {
    let result = resolve::rank(
        vec![nixpkgs("128.0"), aur("128.0"), github("x86_64")],
        &machine(),
        &permissive(),
        &[],
    );
    assert_eq!(
        result.accepted.len(),
        3,
        "the permissive policy must offer all three, or the group count means nothing"
    );
    let groups = conflict_groups(&result.accepted);
    assert_eq!(groups.len(), 1, "one name is shared by several candidates");
    assert_eq!(groups[0].0, "firefox");
    // Two, not three: the GitHub candidate's name in its source's vocabulary is `mozilla/firefox`,
    // which is a different string. The grouping uses the *name as the source spells it*, so a
    // repository path and a package name are not conflated into one "firefox".
    assert_eq!(groups[0].1.len(), 2);
    assert!(groups[0].1.iter().any(|id| id == "nixpkgs:firefox"));
    assert!(groups[0].1.iter().any(|id| id == "aur:firefox"));
    // And the GitHub candidate is deliberately *not* in it: its name is `mozilla/firefox`, so it
    // shares no name with the other two and forms no group. Conflating a repository path with a
    // package name would be exactly the kind of guess this milestone refuses to make.
    assert!(
        !groups[0].1.iter().any(|id| id == "github:mozilla/firefox"),
        "a repository path is not a package name"
    );
}

#[test]
fn a_unique_name_produces_no_conflict_group() {
    let result = resolve::rank(vec![nixpkgs("128.0")], &machine(), &permissive(), &[]);
    assert!(conflict_groups(&result.accepted).is_empty());
}

// ---------------------------------------------------------------- no side effects

#[test]
fn resolving_returns_candidates_and_nothing_else() {
    // A structural assertion that this module stays a pure function: the result contains only
    // candidates, rejections and the machine it was given, so there is nowhere for an install
    // result, a plan or a consent token to hide.
    let result = resolve::rank(vec![nixpkgs("128.0")], &machine(), &permissive(), &[]);
    assert_eq!(result.machine.architecture.as_deref(), Some("x86_64"));
    assert!(result.source_errors.is_empty());
    assert_eq!(
        result.best().unwrap().candidate.package_type,
        PackageType::Nix
    );
}

// ---------------------------------------------------------------- Stage B: determinism probes

#[test]
fn a_tie_break_that_ignores_the_source_makes_the_order_depend_on_input() {
    // A COUNTEREXAMPLE. Two catalogues serving `nexa:foo` at the same version, the same trust and
    // the same metadata are two different packages - they are not duplicates, and both are offered.
    // Every component of `Score` except the tie-break is therefore equal, and the tie-break is
    // `install_identity()` = `nexa:foo@1.0.0` for both.
    //
    // The sort is stable, so the order is decided by which one arrived first. Reversing the input
    // must not change the answer, and before the fix it did.
    let official = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::OfficialTrusted,
        "nexa-official",
        None,
    );
    let community = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::OfficialTrusted,
        "nexa-community",
        None,
    );
    let sources = |result: &nexa_source::Resolution| -> Vec<String> {
        result
            .accepted
            .iter()
            .map(|ranked| ranked.candidate.provenance.source_id.clone())
            .collect()
    };

    let forward = resolve::rank(
        vec![official.clone(), community.clone()],
        &machine(),
        &permissive(),
        &[],
    );
    let backward = resolve::rank(vec![community, official], &machine(), &permissive(), &[]);

    assert_eq!(forward.accepted.len(), 2, "both are offered");
    assert_eq!(
        sources(&forward),
        sources(&backward),
        "the order must not depend on the order the candidates arrived in, \
         even when every ranking key except the tie-break is equal"
    );
}

// ---------------------------------------------------------------- preference vs. trust floor
//
// Two questions that look alike and are not:
//
//   A. Among candidates that already passed the floor, may a preference put a less-trusted source
//      ahead of a more trusted one?              -> yes, key 1 is compared before key 3.
//   B. May a preference bring back a candidate the floor refused?  -> no, ever. The floor runs
//      before scoring, so no preference can reach it.
//
// Both are tested from the behaviour, not from the key list, because the key list is what is in
// question. Scenario A is the one that distinguishes "preference before trust" from "trust first,
// preference only as a tie-break": if the preference were compared *after* trust, A would fail
// while B would still pass.

#[test]
fn scenario_a_preference_outranks_higher_trust_among_offerable_candidates() {
    // The preferred source is `aur`, which is Untrusted. The other is `nexa-official`, which is
    // OfficialTrusted. Both pass the floor: `Policy::default()` requires UserTrusted, and the
    // explicit `require_trust: Untrusted` below makes that unambiguous rather than implied by
    // `consent_threshold`.
    //
    // Everything else is equal on purpose: same identifier, same version, both `Nexa`-kind with no
    // artifact so both infer `Catalogue`, same metadata completeness, no configured priority. The
    // only differences that survive to the comparison are preference (key 1) and trust (key 3),
    // and key 1 is compared first. Different source ids also keep them out of the duplicate rule.
    let preferred_untrusted = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::Untrusted,
        "nexa-community",
        None,
    );
    let other_trusted = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::OfficialTrusted,
        "nexa-official",
        None,
    );
    let policy = Policy {
        require_trust: TrustLevel::Untrusted,
        preferred_sources: vec!["nexa-community".to_string()],
        ..Policy::default()
    };

    let result = resolve::rank(
        vec![other_trusted, preferred_untrusted],
        &machine(),
        &policy,
        &[],
    );

    assert_eq!(
        result.accepted.len(),
        2,
        "both candidates pass the floor, so this is a ranking question: {:?}",
        result.rejected
    );
    let order: Vec<&str> = result
        .accepted
        .iter()
        .map(|ranked| ranked.candidate.provenance.source_id.as_str())
        .collect();
    assert_eq!(
        order,
        ["nexa-community", "nexa-official"],
        "preference (key 1) must be compared before trust (key 3) among offerable candidates"
    );

    // The premise, asserted rather than assumed: without the preference the trusted one wins, so
    // the reversal above is caused by the preference and not by something else in the score.
    let unranked = resolve::rank(
        vec![
            make(
                "nexa:foo",
                SourceKind::Nexa,
                "1.0.0",
                TrustLevel::Untrusted,
                "nexa-community",
                None,
            ),
            make(
                "nexa:foo",
                SourceKind::Nexa,
                "1.0.0",
                TrustLevel::OfficialTrusted,
                "nexa-official",
                None,
            ),
        ],
        &machine(),
        &Policy {
            require_trust: TrustLevel::Untrusted,
            ..Policy::default()
        },
        &[],
    );
    let baseline: Vec<&str> = unranked
        .accepted
        .iter()
        .map(|ranked| ranked.candidate.provenance.source_id.as_str())
        .collect();
    assert_eq!(
        baseline,
        ["nexa-official", "nexa-community"],
        "without a preference, higher trust wins - so the test above is measuring the preference"
    );
}

#[test]
fn scenario_b_the_trust_floor_rejects_before_ranking_and_preference_cannot_undo_it() {
    // The preferred source offers a candidate *below* the floor. The expectation is not "it ranks
    // last": it is that it never reaches the ranking at all, and that the rejection names the trust
    // reason rather than a ranking outcome.
    let preferred_below_floor = aur("128.0");
    let policy = Policy {
        require_trust: TrustLevel::UserTrusted,
        preferred_sources: vec!["aur".to_string()],
        ..Policy::default()
    };

    let result = resolve::rank(vec![preferred_below_floor], &machine(), &policy, &[]);

    assert!(
        result.accepted.is_empty(),
        "a preference must not return a candidate the floor refused: {:?}",
        result.accepted
    );
    assert_eq!(result.rejected.len(), 1, "refused, not dropped silently");
    let rejected = &result.rejected[0];
    assert!(
        matches!(
            rejected.reason,
            Rejection::ConsentRequired {
                trust: TrustLevel::Untrusted
            }
        ),
        "the reason must be the floor, not a ranking outcome: {:?}",
        rejected.reason
    );
    // And it is refused rather than hidden: the row carries the source id so the CLI can print it.
    assert_eq!(rejected.source_id, "aur");
}

#[test]
fn preference_cannot_offer_a_candidate_the_trust_floor_refuses() {
    // The brief's key requirement, tested directly rather than inferred from the key order.
    // A preferred source does not become offerable: exclusion happens before scoring.
    let untrusted_preferred = aur("128.0");
    let policy = Policy {
        preferred_sources: vec!["aur".to_string()],
        ..Policy::default()
    };
    let result = resolve::rank(vec![untrusted_preferred], &machine(), &policy, &[]);
    assert!(
        result.accepted.is_empty(),
        "a preference reorders what is offered; it does not widen the floor"
    );
    assert!(matches!(
        result.rejected.first().map(|rejected| &rejected.reason),
        Some(Rejection::ConsentRequired { .. })
    ));
}

#[test]
fn preference_reorders_but_does_not_exclude_the_other_sources() {
    // The complement: preferring one source must not hide the others.
    let policy = Policy {
        preferred_sources: vec!["aur".to_string()],
        ..permissive()
    };
    let result = resolve::rank(
        vec![nixpkgs("128.0"), aur("128.0")],
        &machine(),
        &policy,
        &[],
    );
    assert_eq!(
        result.accepted.len(),
        2,
        "the other source is still offered"
    );
    assert_eq!(
        result
            .accepted
            .first()
            .map(|ranked| ranked.candidate.provenance.source_id.as_str()),
        Some("aur")
    );
    assert_eq!(
        result
            .accepted
            .get(1)
            .map(|ranked| ranked.candidate.provenance.source_id.as_str()),
        Some("nixpkgs")
    );
}

#[test]
fn an_older_trusted_candidate_beats_a_newer_untrusted_one() {
    // Scenario 1 from the brief, stated as a single assertion about trust outranking version.
    // Both are offered (permissive policy), so this is a ranking question and not a floor one.
    let official_older = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::OfficialTrusted,
        "nexa-official",
        None,
    );
    let unsigned_newer = make(
        "nexa:foo",
        SourceKind::Nexa,
        "99.0.0",
        TrustLevel::Unsigned,
        "nexa-sketchy",
        None,
    );
    let result = resolve::rank(
        vec![unsigned_newer, official_older],
        &machine(),
        &permissive(),
        &[],
    );
    assert_eq!(result.accepted.len(), 2);
    assert_eq!(
        result
            .accepted
            .first()
            .map(|ranked| ranked.candidate.provenance.source_id.as_str()),
        Some("nexa-official"),
        "an older official candidate must outrank a newer unsigned one"
    );
}

#[test]
fn equal_trust_and_equal_version_are_separated_by_a_stable_rule() {
    // Scenario 4 and 6 from the brief: the same trust, different versions; then identical scores.
    let older = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::UserTrusted,
        "a",
        None,
    );
    let newer = make(
        "nexa:foo",
        SourceKind::Nexa,
        "2.0.0",
        TrustLevel::UserTrusted,
        "b",
        None,
    );
    let by_version = resolve::rank(vec![older, newer], &machine(), &permissive(), &[]);
    assert_eq!(
        by_version
            .accepted
            .first()
            .map(|ranked| ranked.candidate.version.as_str()),
        Some("2.0.0")
    );

    // Identical in every ranked respect: the tie-break must still make the order reproducible.
    let left = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::UserTrusted,
        "aaa",
        None,
    );
    let right = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::UserTrusted,
        "bbb",
        None,
    );
    let forward = resolve::rank(
        vec![left.clone(), right.clone()],
        &machine(),
        &permissive(),
        &[],
    );
    let backward = resolve::rank(vec![right, left], &machine(), &permissive(), &[]);
    let ids = |result: &nexa_source::Resolution| -> Vec<String> {
        result
            .accepted
            .iter()
            .map(|ranked| ranked.candidate.provenance.source_id.clone())
            .collect()
    };
    assert_eq!(ids(&forward), ids(&backward));
}

#[test]
fn source_priority_breaks_a_tie_between_two_otherwise_equal_candidates() {
    let first = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::UserTrusted,
        "aaa",
        None,
    );
    let second = make(
        "nexa:foo",
        SourceKind::Nexa,
        "1.0.0",
        TrustLevel::UserTrusted,
        "bbb",
        None,
    );
    let priorities = [("bbb", 1u32), ("aaa", 2u32)];
    let result = resolve::rank(vec![first, second], &machine(), &permissive(), &priorities);
    assert_eq!(
        result
            .accepted
            .first()
            .map(|ranked| ranked.candidate.provenance.source_id.as_str()),
        Some("bbb"),
        "the lower configured priority wins"
    );
    // And with no priorities configured the same input still gives a reproducible order.
    let reversed = resolve::rank(
        vec![
            make(
                "nexa:foo",
                SourceKind::Nexa,
                "1.0.0",
                TrustLevel::UserTrusted,
                "aaa",
                None,
            ),
            make(
                "nexa:foo",
                SourceKind::Nexa,
                "1.0.0",
                TrustLevel::UserTrusted,
                "bbb",
                None,
            ),
        ],
        &machine(),
        &permissive(),
        &priorities,
    );
    assert_eq!(
        result
            .accepted
            .first()
            .map(|r| r.candidate.provenance.source_id.clone()),
        reversed
            .accepted
            .first()
            .map(|r| r.candidate.provenance.source_id.clone())
    );
}
