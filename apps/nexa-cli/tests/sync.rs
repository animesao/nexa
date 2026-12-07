//! `nexa sync`, end to end, through the real binary.
//!
//! The repository is built by the publishing pipeline and served over `file://`, so these tests
//! exercise the whole path a user takes — registration, first-use trust, verification, the atomic
//! copy, and then `search`/`info` reading only verified local metadata — without a network.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use support::Fixture;

#[test]
fn sync_refuses_an_unpinned_first_root_and_names_the_fingerprint() {
    let fixture = Fixture::new();
    fixture.append_config("[paths]\nregistry = \"\"\n");
    // Remove the local registry from the configuration: the signed repository is the source.
    let config = std::fs::read_to_string(&fixture.config).unwrap();
    let stripped: String = config
        .lines()
        .filter(|line| !line.starts_with("registry ="))
        .map(|line| format!("{line}\n"))
        .collect();
    std::fs::write(&fixture.config, stripped).unwrap();

    let repo = fixture.signed_repository();
    let add = fixture.run(&[
        "repo",
        "add",
        "signed",
        &repo.url,
        "--kind",
        "local",
        "--channel",
        "stable",
    ]);
    add.ok();
    assert!(
        add.stderr.contains("no --root-key"),
        "registration warns that a pin is missing: {}",
        add.stderr
    );

    let sync = fixture.run(&["sync", "signed"]);
    sync.failed();
    assert!(
        sync.stderr.contains(&repo.fingerprint),
        "the refusal names the fingerprint to pin: {}",
        sync.stderr
    );
    assert!(
        sync.stderr.contains("--root-key"),
        "the refusal says how to pin it: {}",
        sync.stderr
    );
    // Nothing was installed.
    assert!(
        !fixture
            .cache_dir
            .join("repositories/signed/current")
            .exists()
    );
}

#[test]
fn sync_with_a_pinned_fingerprint_makes_a_usable_local_copy() {
    let fixture = Fixture::new();
    let config = std::fs::read_to_string(&fixture.config).unwrap();
    let stripped: String = config
        .lines()
        .filter(|line| !line.starts_with("registry ="))
        .map(|line| format!("{line}\n"))
        .collect();
    std::fs::write(&fixture.config, stripped).unwrap();

    let repo = fixture.signed_repository();
    fixture
        .run(&[
            "repo",
            "add",
            "signed",
            &repo.url,
            "--kind",
            "local",
            "--channel",
            "stable",
            "--root-key",
            &repo.fingerprint,
        ])
        .ok();

    let sync = fixture.run(&["--json", "sync", "signed"]);
    sync.ok();
    let parsed: serde_json::Value = serde_json::from_str(&sync.stdout).expect("valid JSON");
    let repositories = parsed["repositories"].as_array().expect("array");
    assert_eq!(repositories.len(), 1, "{}", sync.stdout);
    assert_eq!(repositories[0]["id"], "signed");
    assert_eq!(repositories[0]["changed"], true);
    assert_eq!(repositories[0]["root_rotated"], false);
    assert_eq!(
        repositories[0]["root_fingerprint"],
        repo.fingerprint.as_str()
    );
    assert!(repositories[0]["targets_version"].as_u64().unwrap_or(0) >= 1);
    assert!(parsed["error"].is_null());

    // The verified copy is now the package source: no `paths.registry` is configured.
    let search = fixture.run(&["--json", "search", "greeter"]);
    search.ok();
    let hits: serde_json::Value = serde_json::from_str(&search.stdout).expect("valid JSON");
    assert_eq!(hits[0]["id"], "greeter");
    assert_eq!(hits[0]["version"], "2.0.0");
    assert_eq!(hits[0]["channel"], "stable");

    let info = fixture.run(&["info", "greeter"]);
    info.ok();
    assert!(info.stdout.contains("Greets people"), "{}", info.stdout);

    // `repo list` reports the copy's age and validity.
    let list = fixture.run(&["--json", "repo", "list"]);
    list.ok();
    let rows: serde_json::Value = serde_json::from_str(&list.stdout).expect("valid JSON");
    assert_eq!(rows[0]["metadata_expired"], false);
    assert!(rows[0]["metadata_synced_at"].is_string());
    assert_eq!(rows[0]["root_fingerprints"][0], repo.fingerprint.as_str());
}

#[test]
fn offline_reads_report_the_age_and_never_use_the_network() {
    let fixture = Fixture::new();
    let config = std::fs::read_to_string(&fixture.config).unwrap();
    let stripped: String = config
        .lines()
        .filter(|line| !line.starts_with("registry ="))
        .map(|line| format!("{line}\n"))
        .collect();
    std::fs::write(&fixture.config, stripped).unwrap();

    let repo = fixture.signed_repository();
    fixture
        .run(&[
            "repo",
            "add",
            "signed",
            &repo.url,
            "--kind",
            "local",
            "--root-key",
            &repo.fingerprint,
        ])
        .ok();
    fixture.run(&["sync", "signed"]).ok();

    // Delete the source: an offline read must still work, and must not need it.
    std::fs::remove_dir_all(&repo.root).ok();
    let offline = fixture.run(&["--json", "sync", "--offline"]);
    offline.ok();
    let parsed: serde_json::Value = serde_json::from_str(&offline.stdout).expect("valid JSON");
    assert_eq!(parsed["offline"], true);
    let rows = parsed["repositories"].as_array().expect("array");
    assert_eq!(rows[0]["id"], "signed");
    assert!(rows[0]["age_seconds"].as_i64().unwrap_or(-1) >= 0);
    assert_eq!(rows[0]["expired"], false);

    // And the package is still readable while the metadata is valid.
    fixture.run(&["search", "greeter"]).ok();
}

#[test]
fn a_sync_with_no_registered_repository_explains_what_to_do() {
    let fixture = Fixture::new();
    let sync = fixture.run(&["sync"]);
    sync.failed();
    assert!(sync.stderr.contains("nexa repo add"), "{}", sync.stderr);
}

#[test]
fn repo_add_refuses_a_malformed_fingerprint() {
    let fixture = Fixture::new();
    let bad = fixture.run(&[
        "repo",
        "add",
        "signed",
        "https://example.org/repo/",
        "--root-key",
        "not-a-fingerprint",
    ]);
    bad.failed();
    assert!(bad.stderr.contains("64 hex characters"), "{}", bad.stderr);
}
