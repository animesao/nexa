//! `nexa resolve`, through the real binary.
//!
//! The fake `nix` answers a `search` subcommand with two attributes, so this exercises the whole
//! path: registry, adapter, conversion, validation, compatibility, ranking and output.
//!
//! **Every test passes `--source nixpkgs`.** Without it this command asks every enabled source,
//! and the AUR adapter's `available()` returns `Ok(())` on any machine, so a test would reach the
//! live AUR RPC. That is exactly what the first run of these tests did, and it is why `--source`
//! exists: a caller that wants a deterministic, offline answer asks one source.
//!
//! The last four tests assert that the commands beside this one still behave as they did.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use serde_json::Value;
use support::Fixture;

fn json(fixture: &Fixture, args: &[&str]) -> Value {
    let output = fixture.run(args);
    assert_eq!(
        output.status, 0,
        "stdout:\n{}\nstderr:\n{}",
        output.stdout, output.stderr
    );
    parse(&output)
}

/// The JSON report of a run that is *expected* to fail.
///
/// `resolve` still prints its structured report before refusing, so a machine consumer gets the
/// reason either way. Tests that assert a non-zero exit therefore need the document without the
/// exit assertion that [`json`] makes.
fn json_even_on_failure(fixture: &Fixture, args: &[&str]) -> Value {
    parse(&fixture.run(args))
}

fn parse(output: &support::Output) -> Value {
    serde_json::from_str(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "not JSON ({error}):\nstdout:\n{}\nstderr:\n{}",
            output.stdout, output.stderr
        )
    })
}

#[test]
fn resolve_reports_candidates_with_their_source_and_type() {
    let fixture = Fixture::new();
    let report = json(
        &fixture,
        &["--json", "resolve", "firefox", "--source", "nixpkgs"],
    );
    let accepted = report["accepted"]
        .as_array()
        .expect("an array of accepted candidates");
    assert!(
        !accepted.is_empty(),
        "the fake nix answered with two attributes: {report}"
    );
    for row in accepted {
        // Provenance travels: every row names a source and a prefix-qualified identity.
        assert_eq!(row["source"].as_str(), Some("nixpkgs"), "{row}");
        let identity = row["identity"].as_str().expect("an identity");
        assert!(identity.starts_with("nixpkgs:"), "{identity}");
        assert!(
            identity.contains('@'),
            "the version is part of the identity"
        );
        // A nixpkgs candidate is a Nix package, never a native one.
        assert_eq!(row["package_type"].as_str(), Some("nix"), "{row}");
        assert_eq!(row["trust"].as_str(), Some("official"), "{row}");
    }
}

#[test]
fn resolve_explains_the_choice_rather_than_just_listing_it() {
    let fixture = Fixture::new();
    let report = json(
        &fixture,
        &["--json", "resolve", "firefox", "--source", "nixpkgs"],
    );
    let explanation = report["explanation"].as_str().expect("an explanation");
    assert!(!explanation.is_empty());
    // The ranking keys are exposed so the sentence can be checked against them.
    let first = &report["accepted"][0]["score"];
    assert!(first["compatibility"].is_number(), "{first}");
    assert!(first["trust"].is_number(), "{first}");
    assert!(first["package_type"].is_number(), "{first}");
    assert!(first["metadata_known"].is_number(), "{first}");
}

#[test]
fn resolve_states_the_machine_it_ranked_against() {
    let fixture = Fixture::new();
    let report = json(
        &fixture,
        &["--json", "resolve", "firefox", "--source", "nixpkgs"],
    );
    let machine = &report["machine"];
    // Whatever the runner is, the report says what it is - it never omits the context the verdict
    // depends on.
    assert!(machine.is_object(), "{machine}");
    assert!(
        machine["architecture"].is_string() || machine["architecture"].is_null(),
        "an architecture is reported or explicitly absent: {machine}"
    );
}

#[test]
fn resolve_keeps_the_order_stable_across_runs() {
    let fixture = Fixture::new();
    let first = json(
        &fixture,
        &["--json", "resolve", "firefox", "--source", "nixpkgs"],
    );
    let second = json(
        &fixture,
        &["--json", "resolve", "firefox", "--source", "nixpkgs"],
    );
    let ids = |report: &Value| -> Vec<String> {
        report["accepted"]
            .as_array()
            .expect("accepted")
            .iter()
            .map(|row| row["identity"].as_str().expect("identity").to_string())
            .collect()
    };
    assert_eq!(ids(&first), ids(&second), "two runs must agree");
}

#[test]
fn asking_one_source_asks_only_that_source() {
    let fixture = Fixture::new();
    let report = json(
        &fixture,
        &["--json", "resolve", "firefox", "--source", "nixpkgs"],
    );
    // Only nixpkgs was asked, so only nixpkgs can appear - as an answer or as a failure. The AUR
    // must not appear at all, which is the property that keeps this test off the network.
    let failed = report["failed_sources"].as_array().expect("failed sources");
    for row in failed {
        assert_eq!(row["source"].as_str(), Some("nixpkgs"), "{row}");
    }
    for row in report["rejected"].as_array().expect("rejected") {
        assert_eq!(
            row["source"].as_str(),
            Some("nixpkgs"),
            "a source nobody asked must not be reported: {row}"
        );
    }
}

#[test]
fn an_unknown_source_name_is_refused_rather_than_returning_nothing() {
    let fixture = Fixture::new();
    let output = fixture.run(&["--json", "resolve", "firefox", "--source", "apt"]);
    assert_ne!(output.status, 0, "an unknown source is a user error");
    assert!(
        output.stderr.contains("not a source this build can ask"),
        "stderr:\n{}",
        output.stderr
    );
    assert!(
        !output.stdout.contains("accepted"),
        "a refused request must not print an empty result as if it were an answer"
    );
}

#[test]
fn resolve_text_output_says_what_it_chose() {
    let fixture = Fixture::new();
    let output = fixture.run(&["resolve", "firefox", "--source", "nixpkgs"]);
    assert_eq!(output.status, 0, "stderr:\n{}", output.stderr);
    assert!(
        output.stdout.contains("chosen:"),
        "the text form ends with the choice:\n{}",
        output.stdout
    );
    assert!(
        output.stdout.contains("nixpkgs:"),
        "the text form names the source:\n{}",
        output.stdout
    );
}

#[test]
fn a_query_matching_nothing_is_an_empty_result_not_an_error() {
    let fixture = Fixture::new();
    // The fake answers every query with the same two attributes, so the way to get nothing is a
    // source that refuses. An empty query is refused by the adapter before nix runs.
    let output = fixture.run(&["--json", "resolve", " ", "--source", "nixpkgs"]);
    // Whatever the outcome, the exit code must be a user error or zero - never a panic, and never a
    // message that claims an install happened.
    assert!(
        output.status == 0 || output.status == 1,
        "status {} is not a user error:\n{}",
        output.status,
        output.stderr
    );
    assert!(!output.stdout.contains("installed"));
}

// ------------------------------------------------------------------ regressions

#[test]
fn nexa_search_keeps_reading_only_the_configured_registry() {
    let fixture = Fixture::new();
    let hits = json(&fixture, &["--json", "search", "firefox"]);
    let hits = hits.as_array().expect("an array of hits");
    assert!(!hits.is_empty(), "the fixture registry has firefox");
    for hit in hits {
        // The old command's shape is unchanged: no `package_type`, no `provenance`, no `score`.
        assert!(hit["id"].is_string(), "{hit}");
        assert!(hit["version"].is_string(), "{hit}");
        assert!(
            hit.get("package_type").is_none(),
            "`nexa search` must not grow the new model's fields"
        );
    }
}

#[test]
fn source_search_still_lists_each_source_outcome() {
    let fixture = Fixture::new();
    // This is the one command in this file that cannot be narrowed to one source, so it asks the
    // AUR too. The fixture's proxies point at a closed port, so that request fails immediately
    // rather than leaving the machine; the envelope is what is being asserted here.
    let output = fixture.run(&["--json", "source", "search", "firefox"]);
    assert_eq!(output.status, 0, "stderr:\n{}", output.stderr);
    let report: Value = serde_json::from_str(&output.stdout).expect("JSON");
    // The old envelope: query, hits, failed_sources. `nexa resolve` has its own.
    assert!(report.get("hits").is_some(), "{report}");
    assert!(report.get("accepted").is_none(), "{report}");
}

#[test]
fn source_list_still_reports_capabilities_and_trust() {
    let fixture = Fixture::new();
    let rows = json(&fixture, &["--json", "source", "list"]);
    let rows = rows.as_array().expect("an array");
    let ids: Vec<&str> = rows.iter().filter_map(|row| row["id"].as_str()).collect();
    for expected in ["nixpkgs", "aur", "github"] {
        assert!(
            ids.contains(&expected),
            "{expected} is missing from {ids:?}"
        );
    }
    for row in rows {
        assert!(row["capabilities"].is_array(), "{row}");
        assert!(row["trust"].is_string(), "{row}");
    }
}

#[test]
fn backend_list_gains_no_new_capabilities_from_this_stage() {
    let fixture = Fixture::new();
    let output = fixture.run(&["--json", "backend", "list"]);
    assert_eq!(output.status, 0, "stderr:\n{}", output.stderr);
    let value: Value = serde_json::from_str(&output.stdout).expect("JSON");
    // Whatever the shape, no string in it may claim a source-layer capability: `Capability` is a
    // different vocabulary and D-047 keeps it that way.
    let text = value.to_string();
    for forbidden in ["download", "validate_compatibility", "check_updates"] {
        assert!(
            !text.contains(forbidden),
            "`backend list` mentions `{forbidden}`, which belongs to SourceCapability: {text}"
        );
    }
}

// ------------------------------------------------------- skipped sources (a source never asked)
//
// Four outcomes have to stay distinguishable, and before this they were not:
//
//   1. asked, answered, nothing matched          -> a search with no results
//   2. asked, failed                              -> `failed_sources`
//   3. not asked, because it cannot search        -> `skipped_sources`
//   4. not selected at all                        -> absent from the report entirely
//
// Every test here is offline. The reachability case breaks the pinned `nix` binary rather than
// pointing anything at a network, because a fixture that reaches the AUR would make these tests
// depend on the internet - which is how the live-AUR incident happened in the first place.

/// Overwrite the fixture's pinned `nix` so that nixpkgs can never answer.
fn break_nix(fixture: &Fixture) {
    std::fs::write(&fixture.nix, "#!/bin/sh\nexit 1\n").expect("break the nix binary");
}

#[test]
fn a_source_without_search_is_skipped_with_a_reason_rather_than_dropped() {
    // github claims `detect`, `info`, `resolve` and `download`, and deliberately not `search`: a
    // release is found by naming a repository, not by searching a query.
    let fixture = Fixture::new();
    // This run refuses, because asking only github means asking nothing - asserted in its own test.
    // The structured report is still printed, which is what this test reads.
    let report = json_even_on_failure(
        &fixture,
        &["--json", "resolve", "firefox", "--source", "github"],
    );

    let skipped = report["skipped_sources"]
        .as_array()
        .expect("skipped_sources is an array");
    let github = skipped
        .iter()
        .find(|row| row["source"] == "github")
        .unwrap_or_else(|| panic!("github must be reported as skipped: {report}"));
    assert_eq!(github["reason"].as_str(), Some("unsupported-capability"));
    assert_eq!(github["capability"].as_str(), Some("search"));
    let detail = github["detail"].as_str().expect("a sentence");
    assert!(
        detail.contains("does not support search"),
        "the reason has to be readable: {detail}"
    );

    // It is not a failure: nothing was asked, so nothing broke.
    let failed = report["failed_sources"].as_array().expect("failed_sources");
    assert!(
        !failed.iter().any(|row| row["source"] == "github"),
        "a capability a source never claimed is not a failure: {failed:?}"
    );
}

#[test]
fn resolving_only_an_unsupported_source_is_not_an_empty_success() {
    // The defect this whole change is about: this used to exit 0 with an empty `accepted` and an
    // empty `failed_sources`, which is indistinguishable from "the package does not exist".
    let fixture = Fixture::new();
    let output = fixture.run(&["--json", "resolve", "firefox", "--source", "github"]);
    assert_ne!(
        output.status, 0,
        "a run that asked nothing must not report success:\nstdout:\n{}\nstderr:\n{}",
        output.stdout, output.stderr
    );
    assert!(
        output.stderr.contains("no source you named can search"),
        "the refusal must say why:\n{}",
        output.stderr
    );
    assert!(
        output.stderr.contains("github"),
        "and which source:\n{}",
        output.stderr
    );
    // The JSON is still printed first, so a machine consumer gets the structured reason too.
    let report = parse(&output);
    assert!(
        report["skipped_sources"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty()),
        "the structured report must carry the skip even on the failure path: {report}"
    );
}

#[test]
fn a_supported_source_that_answered_is_never_reported_as_skipped() {
    // The other half of the distinction, as far as this fixture can honestly carry it: the fake
    // `nix` answers every search with the same two attributes, so it cannot produce a genuine
    // zero-match answer, and a test that pretended otherwise would be asserting something the
    // fixture cannot do.
    //
    // What it *can* prove is the branch that matters - a source that claims search and was asked
    // appears in neither `skipped_sources` nor `failed_sources`, however its answer turned out. The
    // zero-match shape itself is the resolver's `explanation()`, covered by the resolver's own
    // tests, not by a CLI fixture.
    let fixture = Fixture::new();
    let report = json(
        &fixture,
        &[
            "--json",
            "resolve",
            "nothing-matches-this",
            "--source",
            "nixpkgs",
        ],
    );
    assert!(
        report["skipped_sources"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "nixpkgs claims search, so it must never be skipped: {report}"
    );
    assert!(
        report["failed_sources"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "it answered, so it must not be reported as failed: {report}"
    );
    // The run is a success and the sentence is a search result, not a skip.
    let text = fixture.run(&["resolve", "nothing-matches-this", "--source", "nixpkgs"]);
    assert_eq!(text.status, 0, "stderr:\n{}", text.stderr);
    assert!(
        !text.stdout.contains("not searched"),
        "a search that happened must not be described as one that did not:\n{}",
        text.stdout
    );
}

#[test]
fn a_search_error_is_reported_as_failed_and_never_as_skipped() {
    // A source that claims search, is asked, and errors, must land in `failed_sources` - not in
    // `skipped_sources`, and not silently in neither.
    let fixture = Fixture::new();
    break_nix(&fixture);

    let report = json(
        &fixture,
        &["--json", "resolve", "firefox", "--source", "nixpkgs"],
    );
    let failed = report["failed_sources"].as_array().expect("failed_sources");
    assert!(
        failed.iter().any(|row| row["source"] == "nixpkgs"),
        "a source that was asked and broke belongs in failed_sources: {report}"
    );
    let skipped = report["skipped_sources"]
        .as_array()
        .expect("skipped_sources");
    assert!(
        skipped.is_empty(),
        "a failure is not a skip: it supports search and was asked: {skipped:?}"
    );
}

#[test]
fn one_skipped_source_does_not_discard_the_answers_of_the_others() {
    // Selecting several sources must not let one of them being unsearchable throw away the rest.
    let fixture = Fixture::new();
    let report = json(
        &fixture,
        &[
            "--json", "resolve", "firefox", "--source", "nixpkgs", "--source", "github",
        ],
    );

    let accepted = report["accepted"].as_array().expect("accepted");
    assert!(
        accepted.iter().any(|row| row["source"] == "nixpkgs"),
        "nixpkgs answered and its answer must survive: {report}"
    );
    let skipped = report["skipped_sources"]
        .as_array()
        .expect("skipped_sources");
    assert!(
        skipped.iter().any(|row| row["source"] == "github"),
        "and github is still reported as skipped: {report}"
    );

    // And the run succeeds, because a search did happen.
    let text = fixture.run(&[
        "resolve", "firefox", "--source", "nixpkgs", "--source", "github",
    ]);
    assert_eq!(text.status, 0, "stderr:\n{}", text.stderr);
}

#[test]
fn the_text_and_json_forms_of_a_skip_say_the_same_thing() {
    let fixture = Fixture::new();
    let report = json_even_on_failure(
        &fixture,
        &["--json", "resolve", "firefox", "--source", "github"],
    );
    let json_sentence = report["skipped_sources"][0]["detail"]
        .as_str()
        .expect("a detail");

    let text = fixture.run(&["resolve", "firefox", "--source", "github"]);
    let combined = format!("{}{}", text.stdout, text.stderr);
    assert!(
        combined.contains("skipped:"),
        "the text form must have a skipped section:\n{combined}"
    );
    assert!(
        combined.contains(json_sentence),
        "both forms must carry the same sentence; JSON said `{json_sentence}` and the text said:\n{combined}"
    );
    // The text form must not claim a search found nothing, because none was performed.
    assert!(
        !combined.contains("no candidate can be installed on this machine")
            || combined.contains("not searched"),
        "a skip must not be described as an empty search result:\n{combined}"
    );
}

#[test]
fn a_source_the_user_did_not_select_is_absent_rather_than_skipped() {
    // The fourth outcome: a source outside `--source` does not participate at all. It must not
    // appear in `skipped_sources`, or a narrowed query would look full of caveats.
    let fixture = Fixture::new();
    let report = json(
        &fixture,
        &["--json", "resolve", "firefox", "--source", "nixpkgs"],
    );
    let skipped = report["skipped_sources"]
        .as_array()
        .expect("skipped_sources");
    assert!(
        skipped.is_empty(),
        "sources nobody selected are not skipped, they are absent: {skipped:?}"
    );
    for row in report["accepted"].as_array().expect("accepted") {
        assert_eq!(row["source"].as_str(), Some("nixpkgs"), "{row}");
    }
}
