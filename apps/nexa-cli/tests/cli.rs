//! End-to-end tests through the real `nexa` binary.
//!
//! These run the actual process against a registry on disk and a stateful scripted `nix`, so
//! they cover argument parsing, configuration, repository reads, resolution, the transaction
//! engine, the backend adapter's argv and history - the whole path a user takes.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    // Indexing a JSON value in a test reads more clearly than `get(..).and_then(..)` chains;
    // a wrong shape is a test bug, and the panic message names the value.
    clippy::indexing_slicing
)]

mod support;

use support::{FIREFOX_128, Fixture, HELLO};

#[test]
fn search_finds_packages_and_reports_nothing_as_a_note() {
    let fixture = Fixture::new();

    let output = fixture.run(&["search", "fire"]);
    output.ok();
    assert!(output.stdout.contains("firefox"), "{}", output.stdout);
    assert!(output.stdout.contains("128.0.0"), "{}", output.stdout);

    let empty = fixture.run(&["search", "doesnotexist"]);
    empty.ok();
    assert!(empty.stdout.is_empty(), "{}", empty.stdout);
    assert!(
        empty.stderr.contains("no package matches"),
        "{}",
        empty.stderr
    );
}

#[test]
fn search_json_is_machine_readable() {
    let fixture = Fixture::new();
    let output = fixture.run(&["--json", "search", "hello"]);
    output.ok();
    let parsed: serde_json::Value = serde_json::from_str(&output.stdout).expect("valid JSON");
    let hits = parsed.as_array().expect("array");
    assert_eq!(hits.len(), 1, "{}", output.stdout);
    assert_eq!(hits[0]["id"], "hello");
    assert_eq!(hits[0]["channel"], "stable");
}

#[test]
fn info_shows_the_manifest_fields() {
    let fixture = Fixture::new();
    let output = fixture.run(&["info", "firefox"]);
    output.ok();
    for expected in [
        "firefox",
        "128.0.0",
        "MPL-2.0",
        "x86_64-linux",
        "github:NixOS",
        "stable",
    ] {
        assert!(
            output.stdout.contains(expected),
            "missing `{expected}`:\n{}",
            output.stdout
        );
    }

    let json = fixture.run(&["--json", "info", "firefox"]);
    json.ok();
    let parsed: serde_json::Value = serde_json::from_str(&json.stdout).expect("valid JSON");
    assert_eq!(parsed["id"], "firefox");
    assert_eq!(parsed["version"], "128.0.0");
    assert_eq!(parsed["license"], "MPL-2.0");
    assert_eq!(parsed["attribute"], "firefox");
    assert_eq!(parsed["channel"], "stable");
    assert!(
        parsed["flake"]
            .as_str()
            .expect("flake")
            .starts_with("github:NixOS/nixpkgs/"),
        "{}",
        parsed["flake"]
    );
}

#[test]
fn info_reports_an_unknown_package() {
    let fixture = Fixture::new();
    let output = fixture.run(&["info", "notapackage"]);
    output.failed();
    assert!(output.stderr.contains("no package"), "{}", output.stderr);
}

#[test]
fn a_dry_run_installs_nothing() {
    let fixture = Fixture::new();
    let output = fixture.run(&["install", "hello", "--dry-run"]);
    output.ok();
    assert!(output.stdout.contains("install"), "{}", output.stdout);
    assert!(fixture.profile_paths().is_empty());
    // The dry run is still recorded, marked as such.
    let history = fixture.run(&["history"]);
    history.ok();
    assert!(history.stdout.contains("install"), "{}", history.stdout);
    assert!(history.stdout.contains("(dry run)"), "{}", history.stdout);
}

#[test]
fn install_then_list_then_remove() {
    let fixture = Fixture::new();

    let install = fixture.run(&["install", "hello"]);
    install.ok();
    assert_eq!(fixture.profile_paths(), vec![HELLO.to_string()]);
    assert!(
        install.stdout.contains("generation 1 active"),
        "{}",
        install.stdout
    );

    let list = fixture.run(&["list"]);
    list.ok();
    assert!(list.stdout.contains("hello"), "{}", list.stdout);

    let verify = fixture.run(&["verify"]);
    verify.ok();
    assert!(
        verify.stdout.contains("1 path(s) verified"),
        "{}",
        verify.stdout
    );

    let remove = fixture.run(&["remove", "hello"]);
    remove.ok();
    assert!(
        fixture.profile_paths().is_empty(),
        "{:?}",
        fixture.profile_paths()
    );

    let list = fixture.run(&["list"]);
    list.ok();
    assert!(list.stderr.contains("is empty"), "{}", list.stderr);

    // Removing again is an error, not a silent success.
    let again = fixture.run(&["remove", "hello"]);
    again.failed();
    assert!(again.stderr.contains("not installed"), "{}", again.stderr);
}

#[test]
fn history_records_plan_and_items() {
    let fixture = Fixture::new();
    fixture.run(&["install", "hello"]).ok();

    let history = fixture.run(&["--json", "history"]);
    history.ok();
    let rows: serde_json::Value = serde_json::from_str(&history.stdout).expect("valid JSON");
    let first = &rows.as_array().expect("array")[0];
    assert_eq!(first["kind"], "install");
    assert_eq!(first["status"], "succeeded");
    assert_eq!(first["generation_after"], 1);

    let id = first["id"].as_i64().expect("id");
    let detail = fixture.run(&["--json", "history", "--show", &id.to_string()]);
    detail.ok();
    let detail: serde_json::Value = serde_json::from_str(&detail.stdout).expect("valid JSON");
    assert_eq!(detail["items"][0]["package"], "hello");
    assert_eq!(detail["items"][0]["status"], "installed");
}

#[test]
fn a_build_failure_leaves_the_profile_untouched_and_is_recorded() {
    let fixture = Fixture::new();
    fixture.run(&["install", "hello"]).ok();
    let before = fixture.profile_paths();
    assert_eq!(before, vec![HELLO.to_string()]);

    // Only builds fail; every other command keeps working, which is what a broken derivation
    // looks like in practice.
    std::fs::write(fixture.nix_state.join("fail-build"), "").unwrap();

    let output = fixture.run(&["install", "firefox"]);
    output.failed();
    assert_eq!(
        fixture.profile_paths(),
        before,
        "the profile must be unchanged after a failed build"
    );

    let history = fixture.run(&["--json", "history"]);
    history.ok();
    let rows: serde_json::Value = serde_json::from_str(&history.stdout).expect("valid JSON");
    let all = rows.as_array().expect("array");
    let latest = &all[0];
    assert_eq!(
        latest["status"],
        "failed",
        "history: {}",
        serde_json::to_string_pretty(&rows).unwrap_or_default()
    );
    assert_eq!(latest["kind"], "install");
    // Nothing was left open: a failed build must not look like a crashed process.
    let doctor = fixture.run(&["--json", "doctor"]);
    let report: serde_json::Value = serde_json::from_str(&doctor.stdout).expect("valid JSON");
    for check in report["checks"].as_array().expect("array") {
        assert_ne!(check["name"], "interrupted", "{check}");
    }
}

#[test]
fn rollback_returns_to_an_earlier_generation() {
    let fixture = Fixture::new();
    fixture.run(&["install", "hello"]).ok();
    fixture.run(&["install", "firefox"]).ok();
    assert_eq!(fixture.profile_paths().len(), 2);

    let output = fixture.run(&["rollback", "--generation", "1"]);
    output.ok();
    assert!(output.stdout.contains("generation 1"), "{}", output.stdout);

    // The fake drops later generations, so the profile is back to the single generation that
    // held `hello`.
    let history = fixture.run(&["--json", "history"]);
    history.ok();
    let rows: serde_json::Value = serde_json::from_str(&history.stdout).expect("valid JSON");
    assert_eq!(rows.as_array().expect("array")[0]["kind"], "rollback");
}

#[test]
fn verify_reports_drift_after_the_profile_changes_behind_nexa() {
    let fixture = Fixture::new();
    fixture.run(&["install", "hello"]).ok();

    // Damage the store behind Nexa's back: the store paths recorded during the build are no
    // longer there, while the profile still claims them.
    std::fs::write(fixture.nix_state.join("store"), "").unwrap();
    let output = fixture.run(&["--json", "verify"]);
    output.ok();
    let report: serde_json::Value = serde_json::from_str(&output.stdout).expect("valid JSON");
    // The store paths the profile claimed are gone, so verify says so instead of reporting the
    // store as healthy.
    assert_eq!(report["ok"], 0, "{}", report);
    assert!(
        !report["missing"].as_array().expect("array").is_empty(),
        "{}",
        report
    );
    let history = fixture.run(&["history"]);
    history.ok();
    assert!(history.stdout.contains("verify"), "{}", history.stdout);
}

#[test]
fn doctor_reports_the_environment() {
    let fixture = Fixture::new();
    let output = fixture.run(&["doctor"]);
    output.ok();
    assert!(output.stdout.contains("ok"), "{}", output.stdout);
    assert!(output.stdout.contains("2.24.9"), "{}", output.stdout);
    assert!(output.stdout.contains("nexa-official"), "{}", output.stdout);
    assert!(output.stdout.contains("registry"), "{}", output.stdout);
}

#[test]
fn doctor_fails_when_the_backend_is_missing() {
    let fixture = Fixture::new();
    std::fs::remove_file(&fixture.nix).unwrap();
    let output = fixture.run(&["doctor"]);
    output.failed();
    assert!(
        output.stderr.contains("doctor found problems"),
        "{}",
        output.stderr
    );
    assert!(output.stdout.contains("FAIL  backend"), "{}", output.stdout);
}

#[test]
fn deps_shows_the_dependency_tree() {
    let fixture = Fixture::new();
    let output = fixture.run(&["deps", "firefox"]);
    output.ok();
    // `firefox` has no runtime dependencies in the fixture repository, so the tree is its root
    // plus a note explaining why it stops there.
    assert!(
        output.stdout.contains("firefox 128.0.0"),
        "{}",
        output.stdout
    );
    assert!(
        output.stderr.contains("no runtime dependencies"),
        "{}",
        output.stderr
    );

    let json = fixture.run(&["--json", "deps", "firefox"]);
    json.ok();
    let parsed: serde_json::Value = serde_json::from_str(&json.stdout).expect("valid JSON");
    assert_eq!(parsed["id"], "firefox");
    assert_eq!(parsed["version"], "128.0.0");
    assert!(parsed["dependencies"].as_array().expect("array").is_empty());
}

#[test]
fn profile_list_and_show() {
    let fixture = Fixture::new();
    fixture.run(&["install", "hello"]).ok();
    // The profile is created by the backend on first install, exactly as Nix does. It is a
    // symlink into the store, so `exists()` (which follows links) is the wrong question here.
    let profile_link = fixture.path("state/profiles/default");
    assert!(
        std::fs::symlink_metadata(&profile_link).is_ok(),
        "{} should exist",
        profile_link.display()
    );

    let list = fixture.run(&["--json", "profile", "list"]);
    list.ok();
    let rows: serde_json::Value = serde_json::from_str(&list.stdout).expect("valid JSON");
    let rows = rows.as_array().expect("array");
    assert_eq!(
        rows.len(),
        1,
        "stdout: {} stderr: {}",
        list.stdout,
        list.stderr
    );
    assert_eq!(rows[0]["name"], "default");
    assert_eq!(rows[0]["exists"], true);
    assert_eq!(rows[0]["packages"], 1);
    assert_eq!(rows[0]["generation"], 1);

    let show = fixture.run(&["profile", "show", "default"]);
    show.ok();
    assert!(show.stdout.contains("hello"), "{}", show.stdout);
}

#[test]
fn repo_registration_is_recorded() {
    let fixture = Fixture::new();
    let add = fixture.run(&[
        "repo",
        "add",
        "community-test",
        "https://example.org/repo/",
        "--kind",
        "community",
        "--channel",
        "testing",
    ]);
    add.ok();
    // The configured package source is still the local registry: `repo add` records intent and
    // says so instead of rewriting configuration behind the user's back.
    assert!(add.stdout.contains("registered"), "{}", add.stdout);

    let list = fixture.run(&["--json", "repo", "list"]);
    list.ok();
    let rows: serde_json::Value = serde_json::from_str(&list.stdout).expect("valid JSON");
    let rows = rows.as_array().expect("array");
    assert_eq!(
        rows.len(),
        1,
        "stdout: {} stderr: {}",
        list.stdout,
        list.stderr
    );
    assert_eq!(rows[0]["id"], "community-test");
    assert_eq!(rows[0]["kind"], "community");
    assert_eq!(rows[0]["channels"][0], "testing");

    // Bad input is refused.
    // Sloppy input is refused before anything is written.
    let bad_url = fixture.run(&["repo", "add", "ok-id", "http://insecure/"]);
    bad_url.failed();
    assert!(bad_url.stderr.contains("https"), "{}", bad_url.stderr);

    let bad_kind = fixture.run(&[
        "repo",
        "add",
        "ok-id",
        "https://example.org/",
        "--kind",
        "mine",
    ]);
    bad_kind.failed();
    assert!(
        bad_kind.stderr.contains("unknown repository kind"),
        "{}",
        bad_kind.stderr
    );

    let bad_id = fixture.run(&["repo", "add", "Not An Id", "https://example.org/"]);
    bad_id.failed();
    assert!(bad_id.stderr.contains("repository id"), "{}", bad_id.stderr);

    let bad_channel = fixture.run(&[
        "repo",
        "add",
        "ok-id",
        "https://example.org/",
        "--channel",
        "beta",
    ]);
    bad_channel.failed();
    assert!(
        bad_channel.stderr.contains("unknown channel"),
        "{}",
        bad_channel.stderr
    );

    let remove = fixture.run(&["repo", "remove", "community-test"]);
    remove.ok();
    let list = fixture.run(&["repo", "list"]);
    list.ok();
    assert!(!list.stdout.contains("community-test"), "{}", list.stdout);
}

#[test]
fn a_misconfigured_backend_is_reported_clearly() {
    let fixture = Fixture::new();
    let config = std::fs::read_to_string(&fixture.config).unwrap();
    std::fs::write(
        &fixture.config,
        config.replace("nix_binary = \"", "nix_binary = \"/nonexistent/"),
    )
    .unwrap();
    // A configured `nix` that does not exist must be *reported*, not hidden behind an empty list.
    // It no longer fails the command: on a machine with no Nix, `nexa list` still has native
    // installs to show, and refusing to list them because a Nix path is wrong would make the
    // command unusable exactly where the native path is the only path.
    let output = fixture.run(&["list"]);
    output.ok();
    assert!(
        output.stderr.contains("`nix` is not installed"),
        "{}",
        output.stderr
    );
}

#[test]
fn an_interrupted_operation_is_closed_on_the_next_run() {
    let fixture = Fixture::new();
    fixture.run(&["install", "hello"]).ok();

    // Simulate a process killed between `begin_operation` and the backend call by opening an
    // operation through the same store the CLI uses and never finishing it.
    {
        use nexa_state::{OperationKind, Scope, StateStore};
        let store = StateStore::open(fixture.database()).unwrap();
        store
            .begin_operation(OperationKind::Install, Scope::User, "{}", false)
            .unwrap();
        assert_eq!(store.unfinished_operations().unwrap().len(), 1);
    }

    let history = fixture.run(&["history"]);
    history.ok();
    assert!(
        history.stderr.contains("was interrupted"),
        "{}",
        history.stderr
    );

    let entries = fixture.run(&["--json", "history"]);
    entries.ok();
    let rows: serde_json::Value = serde_json::from_str(&entries.stdout).expect("valid JSON");
    assert_eq!(rows.as_array().expect("array")[0]["status"], "recovered");
}

#[test]
fn invalid_profile_names_are_refused() {
    let fixture = Fixture::new();
    let output = fixture.run(&["--profile", "../escape", "list"]);
    assert_eq!(output.status, 1, "{}", output.stderr);
    assert!(output.stderr.contains("profile name"), "{}", output.stderr);
}

#[test]
fn state_survives_across_invocations() {
    let fixture = Fixture::new();
    fixture.run(&["install", "hello"]).ok();
    assert!(fixture.database().exists());

    let history = fixture.run(&["history"]);
    history.ok();
    assert_eq!(
        history.stdout.matches("install").count(),
        1,
        "{}",
        history.stdout
    );

    // A second install creates a new generation and a second history row.
    fixture.run(&["install", "firefox"]).ok();
    assert_eq!(fixture.profile_paths().len(), 2);
    let history = fixture.run(&["history"]);
    history.ok();
    assert_eq!(
        history.stdout.matches("install").count(),
        2,
        "{}",
        history.stdout
    );
}

#[test]
fn firefox_installs_with_the_documented_store_path() {
    let fixture = Fixture::new();
    fixture.run(&["install", "firefox"]).ok();
    assert_eq!(fixture.profile_paths(), vec![FIREFOX_128.to_string()]);
}
