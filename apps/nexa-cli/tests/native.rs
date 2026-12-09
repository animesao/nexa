//! `nexa install` / `upgrade` / `remove` through a distribution or application manager.
//!
//! The package is a real schema-2 manifest in a real registry on disk, read through the same
//! digest check as everything else. The manager is a `/bin/sh` script that keeps its own list of
//! installed applications, so `install` really changes what `list` reports afterwards — which is
//! what makes the confirmation meaningful rather than a formality.
//!
//! What is *not* covered here: a live apt/dnf/pacman. Those are exercised by the read-only
//! container matrix, and claiming otherwise would be the kind of status this project refuses.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use support::{Fixture, add_flatpak_package};

const CALCULATOR: &str = "org.gnome.Calculator";

fn fixture() -> Fixture {
    let fixture = Fixture::new();
    add_flatpak_package(&fixture.registry);
    fixture
}

/// What the fake flatpak says it has.
fn installed(fixture: &Fixture) -> Vec<String> {
    std::fs::read_to_string(fixture.flatpak_state.join("installed"))
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty())
        .map(ToString::to_string)
        .collect()
}

#[test]
fn install_shows_the_plan_names_the_manager_and_records_a_confirmed_install() {
    let fixture = fixture();
    let output = fixture.run(&["install", "calculator"]);
    output.ok();

    // The plan was shown before anything ran, and it named the identifier the manager uses and
    // the variant it came from — the two things a user needs to check before agreeing.
    assert!(output.stdout.contains("flatpak"), "{}", output.stdout);
    assert!(output.stdout.contains(CALCULATOR), "{}", output.stdout);
    assert!(output.stdout.contains("flathub"), "{}", output.stdout);
    assert!(
        output.stdout.contains("confirmed"),
        "expected a confirmed step:\n{}",
        output.stdout
    );
    assert_eq!(installed(&fixture), vec![CALCULATOR]);

    // The ledger says what happened, and attributes it to the backend that did it.
    let history = fixture.run(&["--json", "history", "--show", "1"]);
    history.ok();
    let parsed: serde_json::Value = serde_json::from_str(&history.stdout).expect("JSON");
    assert_eq!(parsed["kind"], "install");
    assert_eq!(parsed["status"], "succeeded");
    assert_eq!(parsed["items"][0]["package"], "calculator");
    assert_eq!(parsed["items"][0]["backend"], "flatpak");
    assert_eq!(parsed["items"][0]["source"], "flatpak");
    assert_eq!(parsed["items"][0]["status"], "installed");
}

#[test]
fn a_manager_that_exits_zero_and_installs_nothing_is_not_recorded_as_success() {
    let fixture = fixture();
    let output = fixture.run_env(
        &["install", "calculator"],
        &[("NEXA_TEST_FLATPAK_NOOP", "1")],
    );

    // Exit code 1, because the backend did not confirm the change. Nexa does not report an
    // intention as an outcome.
    output.failed();
    assert!(
        output.stderr.contains("did not confirm"),
        "{}",
        output.stderr
    );
    assert!(installed(&fixture).is_empty());

    let history = fixture.run(&["--json", "history", "--show", "1"]);
    history.ok();
    let parsed: serde_json::Value = serde_json::from_str(&history.stdout).expect("JSON");
    assert_eq!(parsed["status"], "ambiguous");
    assert_eq!(parsed["items"][0]["status"], "ambiguous");
}

#[test]
fn a_dry_run_prints_the_plan_asks_nothing_and_records_a_dry_run() {
    let fixture = fixture();
    let output = fixture.run(&["install", "--dry-run", "calculator"]);
    output.ok();
    assert!(output.stdout.contains("dry run"), "{}", output.stdout);
    assert!(installed(&fixture).is_empty());
    // The manager was never asked to change anything: the fake's log holds only the listing it
    // was asked for, not an `install`.
    let log = std::fs::read_to_string(fixture.flatpak_state.join("log")).unwrap_or_default();
    assert!(
        !log.lines().any(|line| line.starts_with("install")),
        "a dry run spawned an install:\n{log}"
    );

    let history = fixture.run(&["--json", "history", "--show", "1"]);
    history.ok();
    let parsed: serde_json::Value = serde_json::from_str(&history.stdout).expect("JSON");
    assert_eq!(parsed["dry_run"], true);
    assert_eq!(parsed["status"], "succeeded");
    assert_eq!(parsed["items"][0]["status"], "planned");
}

#[test]
fn removing_a_package_nexa_installed_needs_no_flag() {
    let fixture = fixture();
    fixture.run(&["install", "calculator"]).ok();
    let output = fixture.run(&["remove", "calculator"]);
    output.ok();
    assert!(installed(&fixture).is_empty(), "{:?}", installed(&fixture));

    let history = fixture.run(&["--json", "history", "--show", "2"]);
    history.ok();
    let parsed: serde_json::Value = serde_json::from_str(&history.stdout).expect("JSON");
    assert_eq!(parsed["kind"], "remove");
    assert_eq!(parsed["status"], "succeeded");
    assert_eq!(parsed["items"][0]["status"], "removed");
}

#[test]
fn removing_a_package_nexa_did_not_install_is_refused_until_take_over() {
    let fixture = fixture();
    // The user installed it themselves, with flatpak. Nexa has no record of it and must not
    // assume it may take it away.
    std::fs::write(
        fixture.flatpak_state.join("installed"),
        format!("{CALCULATOR}\n"),
    )
    .unwrap();

    let refused = fixture.run(&["remove", "calculator"]);
    refused.failed();
    assert!(refused.stderr.contains("--take-over"), "{}", refused.stderr);
    assert_eq!(
        installed(&fixture),
        vec![CALCULATOR],
        "it was removed anyway"
    );

    // The refusal is in the ledger too: a user reading history must see the attempt and why.
    let history = fixture.run(&["--json", "history", "--show", "1"]);
    history.ok();
    let parsed: serde_json::Value = serde_json::from_str(&history.stdout).expect("JSON");
    assert_eq!(parsed["status"], "failed");
    assert!(
        parsed["error"]
            .as_str()
            .is_some_and(|error| error.contains("--take-over")),
        "{parsed}"
    );

    let taken = fixture.run(&["remove", "--take-over", "calculator"]);
    taken.ok();
    assert!(installed(&fixture).is_empty());
}

#[test]
fn installing_a_known_package_that_is_already_there_is_not_a_new_install() {
    let fixture = fixture();
    fixture.run(&["install", "calculator"]).ok();

    // Second time: flatpak is asked to install something it already has, exits zero, and changes
    // nothing. The transition did not happen, so the step is not a confirmation.
    let again = fixture.run(&["install", "calculator"]);
    again.failed();
    assert!(again.stderr.contains("did not confirm"), "{}", again.stderr);

    let history = fixture.run(&["--json", "history", "--show", "2"]);
    history.ok();
    let parsed: serde_json::Value = serde_json::from_str(&history.stdout).expect("JSON");
    assert_eq!(parsed["items"][0]["status"], "ambiguous");
}

#[test]
fn upgrading_a_managed_package_goes_through_its_manager_and_records_an_upgrade() {
    let fixture = fixture();
    fixture.run(&["install", "calculator"]).ok();

    let output = fixture.run(&["upgrade", "calculator"]);
    output.ok();
    assert!(
        output.stdout.contains("flatpak"),
        "expected the manager's plan:\n{}",
        output.stdout
    );

    let history = fixture.run(&["--json", "history", "--show", "2"]);
    history.ok();
    let parsed: serde_json::Value = serde_json::from_str(&history.stdout).expect("JSON");
    assert_eq!(parsed["kind"], "upgrade");
    assert_eq!(parsed["items"][0]["action"], "upgrade");
    assert_eq!(parsed["items"][0]["backend"], "flatpak");
    // The fake keeps the app installed, so the upgrade's result is present: confirmed.
    assert_eq!(parsed["items"][0]["status"], "upgraded");
}

#[test]
fn upgrading_the_whole_profile_refuses_a_backend_flag() {
    let fixture = fixture();
    let output = fixture.run(&["upgrade", "--backend", "flatpak"]);
    output.failed();
    assert!(
        output.stderr.contains("needs a package id"),
        "{}",
        output.stderr
    );
}

#[test]
fn info_says_where_the_package_would_be_installed() {
    let fixture = fixture();

    let info = fixture.run(&["--json", "info", "calculator"]);
    info.ok();
    let value: serde_json::Value = serde_json::from_str(&info.stdout).expect("JSON");
    let route = value["route"].as_str().expect("route");
    // The router's own answer, not a second table: the backend that install would pick.
    assert!(route.starts_with("flatpak "), "{route}");
    // The identifier, not the Nexa id: routing says what the manager will be asked for.
    assert!(route.contains(CALCULATOR), "{route}");

    // And the human output says it in words.
    let text = fixture.run(&["info", "calculator"]);
    text.ok();
    assert!(text.stdout.contains("installs"), "{}", text.stdout);
}

/// Leave a `running` native install in the ledger, as a killed process would.
fn abandon_an_install(fixture: &Fixture, backend: &str, package: &str) -> i64 {
    let store =
        nexa_state::StateStore::open(fixture.state_dir.join(nexa_state::schema::DATABASE_FILE))
            .expect("state store");
    let id = store
        .begin_operation(
            nexa_state::OperationKind::Install,
            nexa_state::Scope::User,
            "{}",
            false,
        )
        .expect("begin");
    store
        .record_items(
            id,
            &[nexa_state::OperationItem {
                package_id: package.to_string(),
                version: None,
                store_path: None,
                action: "install".to_string(),
                status: "pending".to_string(),
                detail: None,
                backend: Some(backend.to_string()),
                source: Some("flatpak".to_string()),
                // The ledger holds the manager's name, so recovery compares like with like.
                identifier: Some(package.to_string()),
            }],
        )
        .expect("items");
    id
}

fn history_status(fixture: &Fixture, id: i64) -> String {
    let shown = fixture.run(&["--json", "history", "--show", &id.to_string()]);
    shown.ok();
    let value: serde_json::Value = serde_json::from_str(&shown.stdout).expect("JSON");
    value["status"].as_str().expect("status").to_string()
}

#[test]
fn an_interrupted_native_install_is_settled_by_asking_the_backend() {
    // Two abandoned installs, differing only in what the fake manager says it has: one finished
    // before the crash, one never started. "Recovered" would be a guess for both.
    let fixture = fixture();
    fixture.seed_flatpak_installed(CALCULATOR);
    let finished = abandon_an_install(&fixture, "flatpak", CALCULATOR);
    let never_started = abandon_an_install(&fixture, "flatpak", "org.gnome.Maps");

    // Run nothing that needs a manager: `history` alone must reconcile.
    assert_eq!(history_status(&fixture, finished), "succeeded");
    assert_eq!(history_status(&fixture, never_started), "failed");
}

#[test]
fn json_install_is_one_document_not_two() {
    // A plan followed by an outcome, each pretty-printed, is two objects on one stream: valid for
    // a human reading top to bottom and unparseable for anything else. The live-apt test found
    // this by failing to parse `install --json`, which is exactly what a consumer would do.
    let fixture = fixture();
    let output = fixture.run(&["--json", "install", "calculator", "--dry-run"]);
    output.ok();
    let document: serde_json::Value =
        serde_json::from_str(&output.stdout).expect("one JSON document");
    assert_eq!(document["status"], "planned");
    assert_eq!(document["plan"]["backends"][0], "flatpak");
    assert!(
        document["outcome"].is_object(),
        "the outcome is not part of the document: {document}"
    );
    // And exactly once: `from_str` would have accepted a prefix, so count the opening brace.
    assert_eq!(
        output.stdout.trim().matches("\n{").count(),
        0,
        "{}",
        output.stdout
    );
}

#[test]
fn json_remove_is_one_document_not_two() {
    // The same rule for `remove`, which had drifted: a plan document was printed before the
    // combined one, so `nexa remove --json` emitted two objects and the live apt job could not
    // parse the result of a removal that had actually worked.
    let fixture = fixture();
    fixture.run(&["install", "calculator"]).ok();
    let output = fixture.run(&["--json", "remove", "calculator"]);
    output.ok();
    let document: serde_json::Value =
        serde_json::from_str(&output.stdout).expect("one JSON document");
    assert_eq!(document["status"], "confirmed");
    assert_eq!(document["plan"]["backends"][0], "flatpak");
    assert_eq!(
        output.stdout.trim().matches("\n{").count(),
        0,
        "{}\n{}",
        output.stdout,
        output.stderr
    );
}

#[test]
fn list_shows_a_native_install_and_stops_showing_it_after_removal() {
    let fixture = fixture();
    fixture.run(&["install", "calculator"]).ok();

    let listed = fixture.run(&["--json", "list"]);
    listed.ok();
    let rows: serde_json::Value = serde_json::from_str(&listed.stdout).expect("JSON");
    let rows = rows.as_array().expect("array");
    assert_eq!(rows.len(), 1, "stdout:\n{}", listed.stdout);
    // The manager's own name, which is what a listing answers: the row is keyed by it.
    assert_eq!(rows[0]["name"], CALCULATOR);
    assert_eq!(rows[0]["backend"], "flatpak");

    fixture.run(&["remove", "calculator"]).ok();
    let after = fixture.run(&["--json", "list"]);
    after.ok();
    let rows: serde_json::Value = serde_json::from_str(&after.stdout).expect("JSON");
    assert!(
        rows.as_array().is_some_and(Vec::is_empty),
        "a removed package is still listed:\n{}",
        after.stdout
    );

    // The blank list says why it is blank rather than printing nothing at all.
    let text = fixture.run(&["list"]);
    text.ok();
    assert!(text.stderr.contains("nothing installed"), "{}", text.stderr);
}

#[test]
fn a_nix_only_package_still_goes_through_the_profile() {
    let fixture = Fixture::new();
    // `hello` is a schema-1 package with a `[build]`, so it keeps going to the transaction
    // engine — the native path is a short circuit, not a replacement.
    let output = fixture.run(&["install", "hello"]);
    output.ok();
    assert!(
        output.stdout.contains("generation"),
        "expected the profile path:\n{}",
        output.stdout
    );
    assert!(!fixture.profile_paths().is_empty());
}

#[test]
fn a_nix_only_package_refuses_a_backend_flag_instead_of_quietly_building_it() {
    let fixture = Fixture::new();
    let output = fixture.run(&["install", "--backend", "flatpak", "hello"]);
    output.failed();
    assert!(
        output
            .stderr
            .contains("no `native`, `flatpak` or `snap` variant"),
        "{}",
        output.stderr
    );
    assert!(fixture.profile_paths().is_empty());
}

#[test]
fn a_backend_flag_for_a_manager_this_machine_does_not_have_is_a_structural_error() {
    let fixture = fixture();
    let output = fixture.run(&["install", "--backend", "apt", "calculator"]);
    output.failed();
    // Either the pin is unknown to the manifest or the backend is missing here; both are refusals
    // with a reason, and neither silently installs through flatpak instead.
    assert!(!output.stderr.is_empty());
    assert!(installed(&fixture).is_empty());
}
