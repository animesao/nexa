//! `nexa update`, end to end, through the real binary.
//!
//! Two things have to be true, and they are the two things the brief separates:
//!
//! 1. **`update` is not `upgrade`.** It refreshes metadata and changes no installed package. A test
//!    that only checked the exit status would pass for an implementation that quietly installed
//!    something.
//! 2. **Partial success is reported as partial.** One source failing must not hide the ones that
//!    worked, and must not be hidden by them.
//!
//! The fixture is a real signed repository served over `file://` and a fake manager on `PATH`, so
//! nothing here needs a network or a system package manager.
//!
//! # The host's privileges are not this test's subject
//!
//! CI runs unprivileged, where apt's metadata refresh correctly needs root; a developer host may be
//! root and refresh it for real. Neither fact may decide whether these tests pass, so they assert on
//! the rows that are about `nexa update` itself - the Nexa repository and the distinction from
//! `upgrade` - and a dedicated test pins what an unprivileged manager must report.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use std::fs;

use support::Fixture;

/// Register the fixture's signed repository, pinned, so `nexa sync` would accept it.
fn registered(fixture: &Fixture) -> String {
    fixture.without_local_registry();
    let repo = fixture.signed_repository();
    fixture
        .run(&[
            "repo",
            "add",
            "nexa-signed",
            &repo.url,
            "--kind",
            "local",
            "--channel",
            "stable",
            "--root-key",
            &repo.fingerprint,
        ])
        .ok();
    repo.fingerprint
}

#[test]
fn update_refreshes_nexa_repositories_and_installs_nothing() {
    let fixture = Fixture::new();
    registered(&fixture);
    let before = fixture.profile_paths();

    let run = fixture.run(&["--json", "update"]);
    let document: serde_json::Value = serde_json::from_str(&run.stdout).expect("one JSON document");
    // Exit status follows the whole machine; `run.ok()` is deliberately not used here.
    assert!(
        run.status == 0 || run.status == 1,
        "unexpected exit {}: {}",
        run.status,
        run.stderr
    );

    // `ok` is about the whole machine: on an unprivileged host apt cannot refresh, and that is a
    // different fact from whether *this* repository refreshed. The row below is the subject.

    let sources = document["sources"].as_array().expect("sources");
    let repository = sources
        .iter()
        .find(|row| row["id"] == "nexa-signed")
        .unwrap_or_else(|| panic!("the repository has no row: {document}"));
    assert_eq!(repository["status"], "refreshed", "{document}");

    // The verified copy really exists now: this is a state change in the cache, not a message.
    assert!(
        fixture
            .cache_dir
            .join("repositories")
            .join("nexa-signed")
            .exists(),
        "no verified copy was written"
    );
    // And nothing was installed: the profile is byte-for-byte what it was.
    assert_eq!(
        fixture.profile_paths(),
        before,
        "update changed the profile"
    );
}

#[test]
fn update_is_not_upgrade() {
    // The distinction the brief insists on. `update` may not reach a manager's changing commands:
    // the profile is untouched, no install/remove/upgrade argv is recorded by the fake managers,
    // and the ledger has no operation in it.
    let fixture = Fixture::new();
    registered(&fixture);
    // Any exit status: the subject is which argv were run, and a manager that needs root is not
    // one of them. See the module note.
    fixture.run(&["update"]);

    // The fixture's only manager is the fake Nix, named `nix` on `PATH`.
    for program in ["nix"] {
        let argv = fixture.path(&format!("fake-bin/{program}.argv"));
        if argv.exists() {
            let text = fs::read_to_string(&argv).unwrap();
            for forbidden in ["install", "remove", "upgrade", "--upgrade"] {
                assert!(
                    !text.contains(forbidden),
                    "`nexa update` ran `{program} {forbidden}`: {text}"
                );
            }
        }
    }
    let history = fixture.run(&["--json", "history"]);
    history.ok();
    let rows: serde_json::Value = serde_json::from_str(&history.stdout).expect("history json");
    let recorded = rows.as_array().map_or(0, Vec::len);
    assert_eq!(
        recorded, 0,
        "update recorded an operation:\n{}",
        history.stdout
    );
}

#[test]
fn a_source_that_fails_is_a_row_and_a_failure_exit() {
    // A pinned fingerprint that is not the repository's: registration is accepted (the pin is
    // checked at sync time), so the refresh fails — and that failure must be visible as that
    // source's own row rather than as a crash or a silent success.
    let fixture = Fixture::new();
    fixture.without_local_registry();
    let repo = fixture.signed_repository();
    fixture
        .run(&[
            "repo",
            "add",
            "nexa-signed",
            &repo.url,
            "--kind",
            "local",
            "--channel",
            "stable",
            "--root-key",
            "0000000000000000000000000000000000000000000000000000000000000000",
        ])
        .ok();

    let run = fixture.run(&["--json", "update"]);
    assert_eq!(
        run.status, 1,
        "a failed source must exit non-zero:\nstdout:\n{}\nstderr:\n{}",
        run.stdout, run.stderr
    );

    let document: serde_json::Value = serde_json::from_str(&run.stdout).expect("one document");
    assert_eq!(document["ok"], false, "{document}");
    let row = document["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .find(|row| row["id"] == "nexa-signed")
        .expect("the failing repository still has a row");
    assert_eq!(row["status"], "failed", "{document}");
    assert!(
        row["detail"]
            .as_str()
            .is_some_and(|detail| !detail.is_empty()),
        "a failure must say why: {document}"
    );
}

#[test]
fn an_unknown_backend_is_refused_rather_than_refreshing_nothing() {
    let fixture = Fixture::new();
    let run = fixture.run(&["update", "--backend", "nosuchmanager"]);
    run.failed();
    assert!(
        run.stderr.contains("nosuchmanager"),
        "the refusal names the backend: {}",
        run.stderr
    );
}

#[test]
fn a_manager_that_needs_root_says_so_instead_of_looking_broken() {
    // The bug this test exists for: in CI, unprivileged, `nexa update` printed
    // "backend `apt` is missing capabilities: repository_management" — which reads as a broken
    // apt. The truth is that refreshing apt's metadata needs root.
    let fixture = Fixture::new();
    registered(&fixture);
    let run = fixture.run(&["--json", "update"]);
    let document: serde_json::Value = serde_json::from_str(&run.stdout).expect("one document");
    for row in document["sources"].as_array().expect("sources") {
        if row["status"] == "needs-privilege" {
            let detail = row["detail"].as_str().unwrap_or_default();
            assert!(
                detail.contains("root"),
                "a privilege refusal must say root: {row}"
            );
            assert!(
                !detail.contains("missing capabilities"),
                "a privilege refusal still reads as a capability bug: {row}"
            );
        }
    }
    // And the sources that are never privileged still refreshed, in the same report.
    assert!(
        document["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .any(|row| row["status"] == "refreshed"),
        "nothing refreshed at all: {document}"
    );
}

#[test]
fn the_text_output_says_nothing_was_installed() {
    let fixture = Fixture::new();
    registered(&fixture);
    let run = fixture.run(&["update"]);
    assert!(
        run.stdout.contains("refreshed"),
        "the text report has a status per source: {}",
        run.stdout
    );
    assert!(
        run.stderr.contains("nothing was installed"),
        "the report says what did not happen: {}",
        run.stderr
    );
}
