//! `nexa publish` end to end: validate → build → package → sign → publish → status.
//!
//! The repository these tests write is a real one: `nexa publish publish` signs a TUF chain, and
//! the assertions read it back through `nexa sync`, which is the client code. Nothing here is a
//! mock of the pipeline; the only stand-in is `nix` itself, which the fixture scripts.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use support::{Fixture, HELLO};

/// A manifest the fake `nix` can build (`hello`), in the `stable` channel.
const PUBLISHABLE: &str = r#"schema = 1

[package]
id = "hello"
name = "Hello"
version = "1.0.0"
description = "Prints a greeting."
license = "MIT"

[compatibility]
systems = ["x86_64-linux"]

[repository]
channel = "stable"

[build]
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "hello"

[metadata]
maintainer = "Test Maintainer"
"#;

/// The same package with a *short* revision.
///
/// It parses: `from_toml_str` accepts abbreviations, because a manifest is readable input. It
/// cannot be published: the publication rules require a full 40-character revision, since an
/// abbreviation can become ambiguous as a repository grows. This is the difference between
/// "parses" and "publishable", and it is what the two checks below pin down.
const UNPUBLISHABLE: &str = r#"schema = 1

[package]
id = "hello"
name = "Hello"
version = "1.0.0"
description = "Prints a greeting."
license = "MIT"

[compatibility]
systems = ["x86_64-linux"]

[repository]
channel = "stable"

[build]
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04"
attribute = "hello"

[metadata]
maintainer = "Test Maintainer"
"#;

/// A manifest that does not parse at all: the flake is a moving branch, which the format
/// validator refuses before any publication rule runs.
const UNPINNED: &str = r#"schema = 1

[package]
id = "hello"
name = "Hello"
version = "1.0.0"
description = "Prints a greeting."
license = "MIT"

[compatibility]
systems = ["x86_64-linux"]

[repository]
channel = "stable"

[build]
flake = "github:NixOS/nixpkgs/nixos-unstable"
attribute = "hello"

[metadata]
maintainer = "Test Maintainer"
"#;

/// Write a manifest into its own directory.
///
/// One directory per manifest on purpose: `nexa-build.json` lives beside the manifest, and a
/// second manifest in the same directory would inherit the first one's build.
fn write_manifest(fixture: &Fixture, text: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let index = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = fixture.path(&format!("package-{index}"));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("package.toml");
    std::fs::write(&path, text).unwrap();
    path
}

/// Create a repository with test keys, and return `(repository, keys)`.
fn init_repository(fixture: &Fixture) -> (std::path::PathBuf, std::path::PathBuf) {
    let repository = fixture.path("repo");
    let keys = fixture.path("keys");
    fixture
        .run(&[
            "publish",
            "init",
            repository.to_str().unwrap(),
            "--id",
            "nexa-test",
            "--name",
            "Nexa Test",
            "--kind",
            "local",
            "--base-url",
            "https://example.invalid/nexa-test/",
            "--channel",
            "stable",
            "--channel",
            "testing",
            "--generate-test-keys",
            keys.to_str().unwrap(),
        ])
        .ok();
    (repository, keys)
}

#[test]
fn validate_separates_a_parsable_manifest_from_a_publishable_one() {
    let fixture = Fixture::new();
    let good = write_manifest(&fixture, PUBLISHABLE);
    let output = fixture.run(&["publish", "validate", good.to_str().unwrap()]);
    output.ok();
    assert!(output.stdout.contains("hello 1.0.0"), "{}", output.stdout);
    assert!(output.stdout.contains("all passed"), "{}", output.stdout);

    // A manifest that parses but cannot be published: the revision is abbreviated.
    let unpublishable = write_manifest(&fixture, UNPUBLISHABLE);
    let output = fixture.run(&["publish", "validate", unpublishable.to_str().unwrap()]);
    output.failed();
    assert!(
        output.stderr.contains("full 40-character revision"),
        "the reason must be named: {}",
        output.stderr
    );

    // A manifest that does not parse at all: the flake is a moving branch.
    let unpinned = write_manifest(&fixture, UNPINNED);
    let output = fixture.run(&["publish", "validate", unpinned.to_str().unwrap()]);
    output.failed();
    assert!(
        output.stderr.contains("is not pinned"),
        "the reason must be named: {}",
        output.stderr
    );
}

#[test]
fn validate_json_reports_a_machine_readable_verdict() {
    let fixture = Fixture::new();
    let good = write_manifest(&fixture, PUBLISHABLE);
    let output = fixture.run(&["--json", "publish", "validate", good.to_str().unwrap()]);
    output.ok();
    let value: serde_json::Value = serde_json::from_str(&output.stdout).unwrap();
    assert_eq!(value["valid"], true);
    assert_eq!(value["id"], "hello");
    assert_eq!(value["channel"], "stable");

    let unpublishable = write_manifest(&fixture, UNPUBLISHABLE);
    let output = fixture.run(&[
        "--json",
        "publish",
        "validate",
        unpublishable.to_str().unwrap(),
    ]);
    output.failed();
    let value: serde_json::Value = serde_json::from_str(&output.stdout).unwrap();
    assert_eq!(value["valid"], false);
    assert!(
        value["errors"][0]
            .as_str()
            .unwrap_or_default()
            .contains("cannot be published"),
        "{value}"
    );
}

#[test]
fn inspect_shows_the_package_without_leaking_anything_secret() {
    let fixture = Fixture::new();
    let (repository, keys) = init_repository(&fixture);
    let manifest = write_manifest(&fixture, PUBLISHABLE);
    let output = fixture.run(&[
        "publish",
        "inspect",
        manifest.to_str().unwrap(),
        "--repository",
        repository.to_str().unwrap(),
    ]);
    output.ok();
    assert!(
        output.stdout.contains("build record absent"),
        "{}",
        output.stdout
    );
    // The key material must never appear in a report, not even a path that names a key.
    let key_files = std::fs::read_dir(&keys)
        .unwrap()
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert!(
        !key_files.is_empty(),
        "the fixture should have generated keys"
    );
    for name in key_files {
        assert!(
            !output.stdout.contains(&name) && !output.stderr.contains(&name),
            "inspect printed a key file name: {name}"
        );
    }
}

#[test]
fn build_writes_a_record_that_names_the_real_store_output() {
    let fixture = Fixture::new();
    let manifest = write_manifest(&fixture, PUBLISHABLE);
    let output = fixture.run(&["publish", "build", manifest.to_str().unwrap()]);
    output.ok();
    assert!(output.stdout.contains(HELLO), "{}", output.stdout);

    let record =
        std::fs::read_to_string(manifest.parent().unwrap().join("nexa-build.json")).unwrap();
    let value: serde_json::Value = serde_json::from_str(&record).unwrap();
    assert_eq!(value["package"], "hello");
    assert_eq!(value["outputs"][0]["store_path"], HELLO);
    let derivation = value["derivation"].as_str().unwrap_or_default();
    assert_eq!(
        std::path::Path::new(derivation).extension(),
        Some(std::ffi::OsStr::new("drv")),
        "the derivation the backend reported is recorded: {value}"
    );
}

#[test]
fn a_build_failure_produces_no_record_and_a_user_error() {
    let fixture = Fixture::new();
    let manifest = write_manifest(&fixture, PUBLISHABLE);
    std::fs::write(fixture.nix_state.join("fail-build"), "1").unwrap();
    let output = fixture.run(&["publish", "build", manifest.to_str().unwrap()]);
    output.failed();
    assert!(
        !manifest.parent().unwrap().join("nexa-build.json").exists(),
        "a failed build must not leave a record that publish would trust"
    );
}

#[test]
fn publishing_refuses_a_build_of_different_manifest_bytes() {
    let fixture = Fixture::new();
    let (repository, keys) = init_repository(&fixture);
    let manifest = write_manifest(&fixture, PUBLISHABLE);
    fixture
        .run(&["publish", "build", manifest.to_str().unwrap()])
        .ok();

    // Edit the manifest after building: the record no longer describes what would be published.
    let edited = PUBLISHABLE.replace("Prints a greeting.", "Prints a farewell.");
    std::fs::write(&manifest, &edited).unwrap();

    let output = fixture.run(&[
        "publish",
        "publish",
        manifest.to_str().unwrap(),
        "--repository",
        repository.to_str().unwrap(),
        "--keys",
        keys.to_str().unwrap(),
    ]);
    output.failed();
    assert!(
        output
            .stderr
            .contains("built from different manifest bytes"),
        "{}",
        output.stderr
    );
    assert!(
        !repository.join("metadata/targets.json").exists()
            || !std::fs::read_to_string(repository.join("stable/index.json"))
                .unwrap()
                .contains("hello"),
        "nothing may reach the index"
    );
}

#[test]
fn the_whole_pipeline_publishes_something_a_client_can_sync() {
    let fixture = Fixture::new();
    fixture.without_local_registry();
    let manifest = write_manifest(&fixture, PUBLISHABLE);
    let (repository, keys) = init_repository(&fixture);

    fixture
        .run(&["publish", "build", manifest.to_str().unwrap()])
        .ok();
    let output = fixture.run(&[
        "publish",
        "publish",
        manifest.to_str().unwrap(),
        "--repository",
        repository.to_str().unwrap(),
        "--keys",
        keys.to_str().unwrap(),
    ]);
    output.ok();
    assert!(
        output.stdout.contains("published hello 1.0.0"),
        "{}",
        output.stdout
    );

    // A client: sync the repository over file:// and install from the copy.
    let fingerprint = {
        let text = std::fs::read_to_string(repository.join("metadata/root.json")).unwrap();
        let signed: nexa_security::tuf::Signed<nexa_security::tuf::RootPayload> =
            serde_json::from_str(&text).unwrap();
        nexa_repository::trust::root_fingerprint(&signed.signed)
    };
    let url = format!("file://{}", repository.display());
    fixture
        .run(&["repo", "add", "nexa-test", &url, "--root-key", &fingerprint])
        .ok();
    fixture.run(&["sync", "nexa-test"]).ok();
    let search = fixture.run(&["search", "hello"]);
    search.ok();
    assert!(search.stdout.contains("hello"), "{}", search.stdout);
}

#[test]
fn publish_is_idempotent_and_refuses_a_changed_version() {
    let fixture = Fixture::new();
    let manifest = write_manifest(&fixture, PUBLISHABLE);
    let (repository, keys) = init_repository(&fixture);
    fixture
        .run(&["publish", "build", manifest.to_str().unwrap()])
        .ok();
    let args = [
        "publish",
        "publish",
        manifest.to_str().unwrap(),
        "--repository",
        repository.to_str().unwrap(),
        "--keys",
        keys.to_str().unwrap(),
    ];
    fixture.run(&args).ok();

    // The same bytes again: a no-op, not an error.
    let second = fixture.run(&args);
    second.ok();
    assert!(second.stdout.contains("no change"), "{}", second.stdout);

    // Different bytes under the same version: refused, and the index is untouched.
    let index_before = std::fs::read_to_string(repository.join("stable/index.json")).unwrap();
    let changed = PUBLISHABLE.replace("Prints a greeting.", "Prints something else.");
    std::fs::write(&manifest, &changed).unwrap();
    fixture
        .run(&["publish", "build", manifest.to_str().unwrap()])
        .ok();
    let third = fixture.run(&args);
    third.failed();
    assert!(
        third.stderr.contains("already published"),
        "{}",
        third.stderr
    );
    assert_eq!(
        std::fs::read_to_string(repository.join("stable/index.json")).unwrap(),
        index_before
    );
}

#[test]
fn dry_run_reports_the_plan_and_writes_nothing() {
    let fixture = Fixture::new();
    let manifest = write_manifest(&fixture, PUBLISHABLE);
    let (repository, keys) = init_repository(&fixture);
    fixture
        .run(&["publish", "build", manifest.to_str().unwrap()])
        .ok();
    let before = std::fs::read_dir(&repository).unwrap().count();

    let output = fixture.run(&[
        "--json",
        "publish",
        "publish",
        manifest.to_str().unwrap(),
        "--repository",
        repository.to_str().unwrap(),
        "--keys",
        keys.to_str().unwrap(),
        "--dry-run",
    ]);
    output.ok();
    let value: serde_json::Value = serde_json::from_str(&output.stdout).unwrap();
    assert_eq!(value["dry_run"], true);
    assert_eq!(value["channel"], "stable");
    assert_eq!(value["conflict"], false);
    assert_eq!(value["metadata"]["targets_now"], serde_json::Value::Null);
    assert_eq!(value["metadata"]["targets_after"], serde_json::Value::Null);
    assert_eq!(
        std::fs::read_dir(&repository).unwrap().count(),
        before,
        "a dry run must not create files"
    );
    assert!(!repository.join("metadata").exists());
}

#[test]
fn package_materialises_the_publication_files() {
    let fixture = Fixture::new();
    let manifest = write_manifest(&fixture, PUBLISHABLE);
    fixture
        .run(&["publish", "build", manifest.to_str().unwrap()])
        .ok();
    let output_dir = fixture.path("out");
    let output = fixture.run(&[
        "publish",
        "package",
        manifest.to_str().unwrap(),
        "--output",
        output_dir.to_str().unwrap(),
    ]);
    output.ok();
    let destination = output_dir.join("packages/hello/1.0.0");
    assert!(destination.join("package.toml").exists());
    let record = std::fs::read_to_string(destination.join("publication.json")).unwrap();
    let value: serde_json::Value = serde_json::from_str(&record).unwrap();
    assert_eq!(value["id"], "hello");
    assert_eq!(value["outputs"][0]["store_path"], HELLO);
    assert_eq!(
        std::fs::read_to_string(destination.join("package.toml")).unwrap(),
        PUBLISHABLE,
        "the packaged manifest is byte-for-byte what will be signed"
    );
    // The file NixOS evaluates to get a derivation, not just a name.
    let descriptor =
        std::fs::read_to_string(output_dir.join("packages/hello/nexa-package.nix")).unwrap();
    assert!(descriptor.contains("builtins.getFlake"), "{descriptor}");
    assert!(descriptor.contains("path = [ \"hello\" ]"), "{descriptor}");
}

#[test]
fn status_reports_build_signature_and_publication_separately() {
    let fixture = Fixture::new();
    let manifest = write_manifest(&fixture, PUBLISHABLE);
    let (repository, keys) = init_repository(&fixture);

    // Before anything: no build, no signature, not published.
    let output = fixture.run(&[
        "--json",
        "publish",
        "status",
        manifest.to_str().unwrap(),
        "--repository",
        repository.to_str().unwrap(),
    ]);
    output.ok();
    let value: serde_json::Value = serde_json::from_str(&output.stdout).unwrap();
    assert_eq!(value["build"]["state"], "absent");
    assert_eq!(value["signed"], false);
    assert_eq!(value["published_here"], false);

    fixture
        .run(&["publish", "build", manifest.to_str().unwrap()])
        .ok();
    fixture
        .run(&[
            "publish",
            "sign",
            "--repository",
            repository.to_str().unwrap(),
            "--keys",
            keys.to_str().unwrap(),
        ])
        .ok();
    fixture
        .run(&[
            "publish",
            "publish",
            manifest.to_str().unwrap(),
            "--repository",
            repository.to_str().unwrap(),
            "--keys",
            keys.to_str().unwrap(),
        ])
        .ok();

    let output = fixture.run(&[
        "--json",
        "publish",
        "status",
        manifest.to_str().unwrap(),
        "--repository",
        repository.to_str().unwrap(),
    ]);
    output.ok();
    let value: serde_json::Value = serde_json::from_str(&output.stdout).unwrap();
    assert_eq!(value["build"]["state"], "current");
    assert_eq!(value["signed"], true);
    assert_eq!(value["published_here"], true);
    assert_eq!(value["manifest_sha256_matches"], true);
    assert!(value["metadata_version"].as_u64().unwrap_or(0) >= 1);
}

#[test]
fn status_says_so_when_the_repository_does_not_exist() {
    let fixture = Fixture::new();
    let manifest = write_manifest(&fixture, PUBLISHABLE);
    let output = fixture.run(&[
        "publish",
        "status",
        manifest.to_str().unwrap(),
        "--repository",
        fixture.path("nowhere").to_str().unwrap(),
    ]);
    output.failed();
    assert!(
        output.stderr.contains("holds no repository"),
        "{}",
        output.stderr
    );
}

#[test]
fn a_publication_is_recorded_in_history() {
    let fixture = Fixture::new();
    let manifest = write_manifest(&fixture, PUBLISHABLE);
    let (repository, keys) = init_repository(&fixture);
    fixture
        .run(&["publish", "build", manifest.to_str().unwrap()])
        .ok();
    fixture
        .run(&[
            "publish",
            "publish",
            manifest.to_str().unwrap(),
            "--repository",
            repository.to_str().unwrap(),
            "--keys",
            keys.to_str().unwrap(),
        ])
        .ok();
    let history = fixture.run(&["history", "--json"]);
    history.ok();
    let value: serde_json::Value = serde_json::from_str(&history.stdout).unwrap();
    assert!(
        value
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["kind"] == "publish"),
        "the publication is in the history: {value}"
    );
}

#[test]
fn an_interrupted_publication_leaves_a_recoverable_repository() {
    let fixture = Fixture::new();
    let manifest = write_manifest(&fixture, PUBLISHABLE);
    let (repository, keys) = init_repository(&fixture);
    fixture
        .run(&["publish", "build", manifest.to_str().unwrap()])
        .ok();
    let args = [
        "publish",
        "publish",
        manifest.to_str().unwrap(),
        "--repository",
        repository.to_str().unwrap(),
        "--keys",
        keys.to_str().unwrap(),
    ];
    fixture.run(&args).ok();

    // The state a crash between the two renames of `write_chain` leaves behind.
    std::fs::rename(
        repository.join("metadata"),
        repository.join(".metadata.old"),
    )
    .unwrap();
    std::fs::create_dir_all(repository.join(".metadata.staging")).unwrap();
    assert!(!repository.join("metadata").exists());

    // Publishing again must restore the old chain instead of failing on a missing metadata dir.
    let second = fixture.run(&args);
    second.ok();
    assert!(repository.join("metadata/targets.json").exists());
    assert!(!repository.join(".metadata.old").exists());
    assert!(!repository.join(".metadata.staging").exists());
}

#[test]
fn publishing_without_keys_says_which_files_are_missing() {
    let fixture = Fixture::new();
    let manifest = write_manifest(&fixture, PUBLISHABLE);
    let (repository, _keys) = init_repository(&fixture);
    fixture
        .run(&["publish", "build", manifest.to_str().unwrap()])
        .ok();
    let empty = fixture.path("no-keys");
    std::fs::create_dir_all(&empty).unwrap();
    let output = fixture.run(&[
        "publish",
        "publish",
        manifest.to_str().unwrap(),
        "--repository",
        repository.to_str().unwrap(),
        "--keys",
        empty.to_str().unwrap(),
    ]);
    output.failed();
    assert!(
        output.stderr.contains("root.key"),
        "the message names the missing key: {}",
        output.stderr
    );
}
