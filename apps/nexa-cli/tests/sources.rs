//! `nexa source list|info|search`, through the real binary.
//!
//! No source here touches the network or a package manager: `list` and `info` only ask each adapter
//! what it can do, and `search` is run against sources that fail immediately because `nix` is absent
//! from the fixture's `PATH`. That failure is the point of the last test - an unreachable source has
//! to be *named*, not silently omitted, or "no results" and "nothing was asked" become the same
//! output.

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
fn source_list_reports_every_source_with_its_trust_and_capabilities() {
    let fixture = Fixture::new();
    let rows = json(&fixture, &["--json", "source", "list"]);
    let rows = rows.as_array().expect("an array of sources");
    assert!(!rows.is_empty(), "the build knows at least one source");

    let ids: Vec<&str> = rows.iter().filter_map(|row| row["id"].as_str()).collect();
    // The three adapters this build ships are all listed, whether or not they are usable here.
    for expected in ["nixpkgs", "aur", "github"] {
        assert!(
            ids.contains(&expected),
            "{expected} is missing from {ids:?}"
        );
    }
}

#[test]
fn a_listed_source_states_whether_an_install_needs_consent() {
    let fixture = Fixture::new();
    let rows = json(&fixture, &["--json", "source", "list"]);
    let rows = rows.as_array().expect("an array of sources");
    for row in rows {
        let trust = row["trust"].as_str().expect("trust is a string");
        let requires = row["requires_consent"]
            .as_bool()
            .expect("requires_consent is a boolean");
        // The mapping is the security rule, so it is asserted rather than trusted: the two low
        // levels must demand a flag and the others must not.
        match trust {
            "untrusted" | "unsigned" => assert!(requires, "{trust} must require consent"),
            "user-trusted" | "community-trusted" | "official" => {
                assert!(!requires, "{trust} must not require consent");
            }
            other => panic!("unknown trust level {other}"),
        }
    }
}

#[test]
fn source_info_names_the_capabilities_it_does_not_have() {
    let fixture = Fixture::new();
    let value = json(&fixture, &["--json", "source", "info", "nixpkgs"]);
    assert_eq!(value["id"], "nixpkgs");
    let supported: Vec<&str> = value["capabilities"]
        .as_array()
        .expect("capabilities")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(supported.contains(&"search"));
    assert!(!supported.contains(&"install"), "nixpkgs does not install");

    // The absences are printed, so a user learns before trying that `nexa source install` does not
    // exist for it.
    let unsupported: Vec<&str> = value["unsupported"]
        .as_array()
        .expect("unsupported")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(unsupported.contains(&"install"));
    assert!(unsupported.contains(&"remove"));
    assert!(!unsupported.contains(&"search"));
}

#[test]
fn source_info_of_an_unknown_source_lists_the_known_ones() {
    let fixture = Fixture::new();
    let output = fixture.run(&["source", "info", "not-a-source"]);
    assert_ne!(output.status, 0, "an unknown source is an error");
    let text = format!("{}{}", output.stdout, output.stderr);
    assert!(text.contains("unknown source `not-a-source`"), "{text}");
    assert!(text.contains("nixpkgs"), "{text}");
}

#[test]
fn a_search_reports_the_sources_it_could_not_reach() {
    let fixture = Fixture::new();
    // `source search` has no `--source`, so it asks everything and the AUR is in that set. The
    // fixture cuts the network off (see `Fixture::command`), so the AUR fails at connect time in
    // milliseconds instead of being contacted: this test asserts the *shape* of the report, and it
    // must never depend on what a real server would have said.
    let value = json(&fixture, &["--json", "source", "search", "hello"]);
    assert_eq!(value["query"], "hello");
    assert!(value["hits"].is_array(), "{value}");
    let failures = value["failed_sources"]
        .as_array()
        .expect("failed_sources is an array");
    for failure in failures {
        assert!(failure["source"].is_string(), "{failure}");
        assert!(failure["reason"].is_string(), "{failure}");
    }
}

#[test]
fn the_plain_text_list_says_what_the_trust_column_means() {
    let fixture = Fixture::new();
    let output = fixture.run(&["source", "list"]);
    assert_eq!(output.status, 0, "{}", output.stderr);
    assert!(output.stdout.contains("source"), "{}", output.stdout);
    // The rule is printed once, not left for the user to infer from a column.
    let text = format!("{}{}", output.stdout, output.stderr);
    assert!(text.contains("--allow-untrusted"), "{text}");
}

#[test]
fn a_configured_source_is_reported_as_configured_and_never_as_reachable() {
    // `configured` is a statement about configuration, which is all a synchronous, no-I/O check can
    // answer. It must not silently become a claim that a source works.
    //
    // The first half is a plain `source list`: every registered source is configured, `available` is
    // gone from the JSON, and the text output does not use that word.
    let fixture = Fixture::new();

    let rows = json(&fixture, &["--json", "source", "list"]);
    let rows = rows.as_array().expect("an array of sources");
    assert!(!rows.is_empty(), "the build knows at least one source");
    for row in rows {
        assert!(
            row.get("available").is_none(),
            "`available` must be gone from the JSON: it claimed more than was checked: {row}"
        );
        assert!(
            row["configured"]
                .as_bool()
                .unwrap_or_else(|| panic!("`configured` is a boolean: {row}")),
            "a registered source is configured, whatever the network is doing: {row}"
        );
        assert!(
            row["enabled"].as_bool().unwrap_or(false),
            "and enabled, which is a separate fact again: {row}"
        );
    }

    let text = fixture.run(&["source", "list"]);
    assert_eq!(text.status, 0, "{}", text.stderr);
    assert!(
        text.stdout.contains("configured"),
        "the column is named for what it checks: {}",
        text.stdout
    );
    assert!(
        !text.stdout.to_ascii_lowercase().contains("available"),
        "no output line may call a source available: {}",
        text.stdout
    );

    // The second half proves the two facts are independent without any network at all: `configured`
    // is a configuration answer, and a source can stop working while staying configured.
    //
    // The nix binary this fixture pins in `[backend] nix_binary` is overwritten with something that
    // refuses to run, which is a failure `available()` cannot see - it does no I/O, so nixpkgs stays
    // configured - but that nixpkgs' `search` cannot survive. Asking nixpkgs alone keeps every other
    // source out of it: `source search` has no `--source` and would ask the AUR, which is how an
    // earlier version of this test made a real request from CI.
    assert!(
        fixture.nix.exists(),
        "the fixture pins a nix binary: {}",
        fixture.nix.display()
    );
    // Same path, same mode, new contents: the adapter still finds it, so `available()` is happy.
    std::fs::write(&fixture.nix, "#!/bin/sh\nexit 1\n").expect("break the nix binary");

    let report = json(
        &fixture,
        &["--json", "resolve", "firefox", "--source", "nixpkgs"],
    );
    let failures = report["failed_sources"]
        .as_array()
        .expect("failed_sources is an array");
    assert!(
        failures
            .iter()
            .any(|failure| failure["source"] == "nixpkgs"),
        "a source `source list` still calls configured must be *named* when it cannot answer, \
         not reported as available: {report}"
    );
    assert!(
        report["accepted"].as_array().is_some_and(Vec::is_empty),
        "and it contributed no candidate: {report}"
    );

    // And it is still configured, which is the point: the two facts disagree on purpose.
    let after = json(&fixture, &["--json", "source", "list"]);
    let nixpkgs_row = after
        .as_array()
        .expect("an array")
        .iter()
        .find(|row| row["id"] == "nixpkgs")
        .expect("nixpkgs is listed");
    assert_eq!(
        nixpkgs_row["configured"],
        Value::Bool(true),
        "a broken binary does not make a source unconfigured: {nixpkgs_row}"
    );
}
