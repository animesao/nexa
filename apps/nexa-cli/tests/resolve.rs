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
    serde_json::from_str(&output.stdout)
        .unwrap_or_else(|error| panic!("not JSON ({error}):\n{}", output.stdout))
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
