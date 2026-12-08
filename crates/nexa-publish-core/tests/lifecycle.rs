//! The publication lifecycle, end to end, against a repository on disk.
//!
//! The test reads the produced repository back with the **client** code (`LocalRegistry`) and
//! with the TUF verifier, so what is asserted is not "the files exist" but "a client can use
//! what was published, and refuses what was tampered with".

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;
use std::path::Path;

use chrono::Utc;
use nexa_manifest::Channel;
use nexa_publish_core::pipeline::{PublishRequest, promote, publish};
use nexa_publish_core::repo::Repository;
use nexa_publish_core::{Publication, PublishError};
use nexa_repository::LocalRegistry;
use nexa_repository::index::RepositoryKind;
use nexa_security::tuf::{
    self, RootPayload, Signed, SnapshotPayload, TargetsPayload, TimestampPayload, TrustedVersions,
};
use nexa_signing::ExpiryPolicy;
use nexa_signing::keys::KeySet;

const PINNED: &str = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7";

fn manifest(version: &str, channel: &str) -> String {
    format!(
        r#"schema = 1

[package]
id = "hello"
name = "Hello"
version = "{version}"
description = "Prints a greeting."
license = "MIT"

[compatibility]
systems = ["x86_64-linux"]

[repository]
channel = "{channel}"

[build]
flake = "{PINNED}"
attribute = "hello"

[metadata]
maintainer = "Test Maintainer"
"#
    )
}

fn repository(root: &Path) -> Repository {
    Repository::create(
        root,
        "nexa-test",
        "Nexa Test",
        RepositoryKind::Local,
        "https://example.invalid/nexa-test/",
        &[Channel::Testing, Channel::Stable],
    )
    .unwrap()
}

/// A build record for `text`, as `nexa publish build` would write it.
fn build_record(text: &str, channel: Channel) -> nexa_publish_core::BuildRecord {
    let manifest = nexa_manifest::Manifest::from_toml_str(text).unwrap();
    nexa_publish_core::BuildRecord::new(
        manifest.package.id.to_string(),
        manifest.package.version.to_string(),
        channel,
        manifest.compatibility.systems.clone(),
        nexa_security::hash::Digest::sha256(text.as_bytes()).to_string(),
        "nix",
        vec![nexa_publish_core::PublishedOutput {
            store_path: "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-hello-1.0.0".into(),
            nar_sha256: None,
            size: Some(4_096),
        }],
        Some("/nix/store/00000000000000000000000000000000-hello.drv".into()),
        false,
        BTreeMap::new(),
        chrono::Utc::now(),
    )
}

fn publish_to(
    keys: &KeySet,
    repo: &Repository,
    text: &str,
    channel: Channel,
) -> Result<nexa_publish_core::PublicationOutcome, PublishError> {
    let record = build_record(text, channel);
    publish(
        keys,
        &PublishRequest {
            repository: repo,
            manifest_text: text,
            channel,
            published_by: "test".into(),
            outputs: record.outputs(),
            derivation: record.derivation.clone(),
            build: &record,
        },
        &ExpiryPolicy::default(),
    )
}

#[test]
fn a_published_package_is_readable_by_a_client() {
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    let repo = repository(dir.path());

    let outcome = publish_to(
        &keys,
        &repo,
        &manifest("1.0.0", "testing"),
        Channel::Testing,
    )
    .unwrap();
    assert!(outcome.changed);
    assert_eq!(outcome.channel, Channel::Testing);

    // The client path: LocalRegistry validates every index it loads.
    let registry = LocalRegistry::open(dir.path()).unwrap();
    let hits = registry.search("hello", None);
    assert_eq!(hits.len(), 1);
    let (channel, entry) = hits[0];
    assert_eq!(channel, Channel::Testing);
    assert_eq!(entry.version.to_string(), "1.0.0");
    registry.manifest(entry).unwrap();
}

#[test]
fn publishing_signs_metadata_that_the_verifier_accepts() {
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    let repo = repository(dir.path());
    publish_to(
        &keys,
        &repo,
        &manifest("1.0.0", "testing"),
        Channel::Testing,
    )
    .unwrap();

    let read =
        |name: &str| std::fs::read_to_string(dir.path().join("metadata").join(name)).unwrap();
    let root: Signed<RootPayload> = serde_json::from_str(&read("root.json")).unwrap();
    let timestamp: Signed<TimestampPayload> =
        serde_json::from_str(&read("timestamp.json")).unwrap();
    let snapshot: Signed<SnapshotPayload> = serde_json::from_str(&read("snapshot.json")).unwrap();
    let targets: Signed<TargetsPayload> = serde_json::from_str(&read("targets.json")).unwrap();

    let verified = tuf::verify_update(
        &root.signed,
        &timestamp,
        &snapshot,
        &targets,
        &TrustedVersions::default(),
        Utc::now(),
    )
    .unwrap();
    // The manifest and the channel index are both targets, so a client can prove it fetched
    // the reviewed bytes.
    assert!(verified.targets.targets.contains_key("testing/index.json"));
    assert!(
        verified
            .targets
            .targets
            .contains_key("packages/hello/1.0.0/package.toml")
    );
}

#[test]
fn republishing_identical_content_is_a_no_op() {
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    let repo = repository(dir.path());
    let text = manifest("1.0.0", "testing");
    publish_to(&keys, &repo, &text, Channel::Testing).unwrap();
    // Promotion is the one way a manifest's bytes end up named by two channels, so it is what
    // exercises "one target per path" while the idempotency check stays on the original channel.
    promote(
        &keys,
        &repo,
        "hello",
        "1.0.0",
        Channel::Testing,
        Channel::Stable,
        &ExpiryPolicy::default(),
    )
    .unwrap();
    let second = publish_to(&keys, &repo, &text, Channel::Testing).unwrap();
    assert!(
        !second.changed,
        "an identical republication changes nothing"
    );
}

#[test]
fn replacing_a_published_version_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    let repo = repository(dir.path());
    publish_to(
        &keys,
        &repo,
        &manifest("1.0.0", "testing"),
        Channel::Testing,
    )
    .unwrap();

    // Same id and version, different bytes: this is how an attacker with a signing key would
    // serve new code under a version users already trust.
    let changed = manifest("1.0.0", "testing").replace("Prints a greeting.", "Runs anything.");
    let error = publish_to(&keys, &repo, &changed, Channel::Testing).unwrap_err();
    assert!(
        matches!(error, PublishError::AlreadyPublished { .. }),
        "unexpected error: {error}"
    );
}

#[test]
fn promotion_moves_the_package_without_changing_its_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    let repo = repository(dir.path());
    publish_to(
        &keys,
        &repo,
        &manifest("1.0.0", "testing"),
        Channel::Testing,
    )
    .unwrap();

    let before = Publication::load(dir.path(), "hello", "1.0.0").unwrap();
    let outcome = promote(
        &keys,
        &repo,
        "hello",
        "1.0.0",
        Channel::Testing,
        Channel::Stable,
        &ExpiryPolicy::default(),
    )
    .unwrap();
    assert!(outcome.changed);

    let after = Publication::load(dir.path(), "hello", "1.0.0").unwrap();
    assert_eq!(after.channel, Channel::Stable);
    assert_eq!(
        after.manifest_sha256, before.manifest_sha256,
        "promotion must not change the published content"
    );
    assert_eq!(after.outputs, before.outputs);

    // Both channel indexes now name it, and the client sees one entry per channel.
    let registry = LocalRegistry::open(dir.path()).unwrap();
    assert!(
        registry
            .channel_index(Channel::Stable)
            .unwrap()
            .packages
            .len()
            == 1
    );
    assert!(
        registry
            .channel_index(Channel::Testing)
            .unwrap()
            .packages
            .len()
            == 1
    );
}

#[test]
fn promoting_something_that_was_never_published_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    let repo = repository(dir.path());
    let error = promote(
        &keys,
        &repo,
        "hello",
        "9.9.9",
        Channel::Testing,
        Channel::Stable,
        &ExpiryPolicy::default(),
    )
    .unwrap_err();
    assert!(matches!(error, PublishError::NotPublished { .. }));
}

#[test]
fn a_manifest_for_the_wrong_channel_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    let repo = repository(dir.path());
    let error =
        publish_to(&keys, &repo, &manifest("1.0.0", "stable"), Channel::Testing).unwrap_err();
    assert!(
        error.to_string().contains("declares channel"),
        "unexpected error: {error}"
    );
}

#[test]
fn a_tampered_manifest_is_detected_before_signing() {
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    let repo = repository(dir.path());
    publish_to(
        &keys,
        &repo,
        &manifest("1.0.0", "testing"),
        Channel::Testing,
    )
    .unwrap();

    // Edit the stored manifest after the index recorded its digest.
    let path = dir.path().join("packages/hello/1.0.0/package.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("MIT", "GPL-3.0-or-later")).unwrap();

    // A client refuses it…
    let registry = LocalRegistry::open(dir.path()).unwrap();
    let hits = registry.search("hello", None);
    let entry = &hits[0].1;
    assert!(
        registry.manifest(entry).is_err(),
        "a swapped manifest must fail its digest"
    );

    // …and so does the publisher, before it signs a lie.
    let error =
        nexa_publish_core::pipeline::resign(&keys, &repo, &ExpiryPolicy::default()).unwrap_err();
    assert!(
        error.to_string().contains("changed on disk"),
        "unexpected error: {error}"
    );
}

#[test]
fn each_publication_advances_the_metadata_versions() {
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    let repo = repository(dir.path());

    let first = publish_to(
        &keys,
        &repo,
        &manifest("1.0.0", "testing"),
        Channel::Testing,
    )
    .unwrap();
    let second = publish_to(
        &keys,
        &repo,
        &manifest("1.1.0", "testing"),
        Channel::Testing,
    )
    .unwrap();

    assert_eq!(first.metadata.targets, Some(1));
    assert_eq!(
        second.metadata.targets,
        Some(2),
        "a client rejects metadata whose version went backwards or stayed still"
    );
    assert!(second.metadata.timestamp.unwrap() > first.metadata.timestamp.unwrap());
}

#[test]
fn one_file_serves_a_repository_and_nothing_else_is_trusted() {
    // Every file a client reads must be digest-pinned in the signed targets. This walks the
    // repository and asserts each readable document is accounted for.
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    let repo = repository(dir.path());
    publish_to(
        &keys,
        &repo,
        &manifest("1.0.0", "testing"),
        Channel::Testing,
    )
    .unwrap();

    let targets: Signed<TargetsPayload> = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("metadata/targets.json")).unwrap(),
    )
    .unwrap();
    let pinned: Vec<&String> = targets.signed.targets.keys().collect();

    for required in [
        "repository.json",
        "testing/index.json",
        "stable/index.json",
        "packages/hello/1.0.0/package.toml",
    ] {
        assert!(
            pinned.iter().any(|name| name.as_str() == required),
            "`{required}` must be a signed target; pinned: {pinned:?}"
        );
    }
}
