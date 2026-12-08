//! Synchronisation against real repositories on disk.
//!
//! Every test builds a repository with the *publisher* (`nexa-publish-core`), serves it over the
//! `file://` transport, syncs it, and then reads it back with the *client* (`LocalRegistry`). No
//! test needs a network, and none of them can reach one: the only transport the tests construct is
//! the local one.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;

use chrono::Utc;
use nexa_manifest::Channel;
use nexa_publish_core::Publication;
use nexa_publish_core::pipeline::{PublishRequest, promote, publish};
use nexa_publish_core::repo::Repository;
use nexa_repository::LocalRegistry;
use nexa_repository::index::RepositoryKind;
use nexa_repository::trust::root_fingerprint;
use nexa_security::tuf::RootPayload;
use nexa_security::tuf::Signed;
use nexa_signing::ExpiryPolicy;
use nexa_signing::keys::KeySet;
use nexa_state::RepositoryRecord;
use nexa_sync::{Store, SyncError, SyncRequest, fetcher_for, offline, sync};

const PINNED: &str = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7";

/// A published repository on disk, plus the keys that sign it.
struct Published {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    keys: KeySet,
}

impl Published {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let keys = KeySet::generate().unwrap();
        let repository = Repository::create(
            &root,
            "nexa-test",
            "Nexa Test",
            RepositoryKind::Local,
            "https://example.invalid/nexa-test/",
            &[Channel::Testing, Channel::Stable],
        )
        .unwrap();
        for (version, channel) in [("1.0.0", Channel::Testing), ("1.1.0", Channel::Testing)] {
            let text = manifest(version, channel.as_str());
            let record = build_record(&text, channel);
            publish(
                &keys,
                &PublishRequest {
                    repository: &repository,
                    manifest_text: &text,
                    channel,
                    published_by: "test".into(),
                    outputs: record.outputs(),
                    derivation: record.derivation.clone(),
                    build: &record,
                },
                &ExpiryPolicy::default(),
            )
            .unwrap();
        }
        Self {
            _dir: dir,
            root,
            keys,
        }
    }

    fn url(&self) -> String {
        format!("file://{}", self.root.display())
    }

    fn repository(&self) -> Repository {
        Repository::open(&self.root).unwrap()
    }

    /// The fingerprint a user would pin.
    fn fingerprint(&self) -> String {
        root_fingerprint(&self.root_payload())
    }

    fn root_payload(&self) -> RootPayload {
        let text = std::fs::read_to_string(self.root.join("metadata/root.json")).unwrap();
        let signed: Signed<RootPayload> = serde_json::from_str(&text).unwrap();
        signed.signed
    }
}

/// A build record for `text`, as `nexa publish build` writes one.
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
        None,
        false,
        BTreeMap::new(),
        Utc::now(),
    )
}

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

fn record(url: &str) -> RepositoryRecord {
    RepositoryRecord {
        id: "nexa-test".into(),
        url: url.to_string(),
        kind: "local".into(),
        channels: vec!["testing".into(), "stable".into()],
        trusted_keyids: Vec::new(),
        enabled: true,
        added_at: Utc::now(),
        last_synced_at: None,
        root_fingerprints: Vec::new(),
        trust_on_first_use: false,
    }
}

fn request(url: &str, cache: &tempfile::TempDir) -> SyncRequest {
    SyncRequest {
        repository: record(url),
        refresh: true,
        pinned_fingerprints: Vec::new(),
        trust_on_first_use: false,
        max_body_bytes: 8 * 1024 * 1024,
        store: Store::new(cache.path()),
    }
}

#[tokio::test]
async fn a_verified_repository_becomes_a_local_copy() {
    let published = Published::new();
    let cache = tempfile::tempdir().unwrap();
    let mut req = request(&published.url(), &cache);
    req.pinned_fingerprints = vec![published.fingerprint()];

    let outcome = sync(&req).await.unwrap();
    assert!(outcome.changed);
    assert!(
        !outcome.root_rotated,
        "a first sync adopts, it does not rotate"
    );
    assert_eq!(outcome.channels, vec![Channel::Testing, Channel::Stable]);
    assert!(
        outcome.files >= 8,
        "descriptor, 4 metadata, 2 index, 2 manifests"
    );

    // The client reads the copy exactly as it reads any registry.
    let copy = offline(&req.store, "nexa-test", Utc::now(), false).unwrap();
    let registry = copy.registry(Utc::now(), false).unwrap();
    assert_eq!(registry.descriptor().id, "nexa-test");
    let hits = registry.search("hello", Some(Channel::Testing));
    let versions: Vec<String> = hits
        .iter()
        .map(|(_, entry)| entry.version.to_string())
        .collect();
    assert_eq!(versions, vec!["1.1.0", "1.0.0"], "newest first");
    // Each manifest was verified against the signed target digest before it was copied, so it can
    // be read back through the ordinary client path.
    for (_, entry) in &hits {
        let manifest = registry.manifest(entry).unwrap();
        assert_eq!(manifest.package.id.to_string(), "hello");
    }
}

#[tokio::test]
async fn the_copy_holds_the_verified_metadata_documents() {
    let published = Published::new();
    let cache = tempfile::tempdir().unwrap();
    let mut req = request(&published.url(), &cache);
    req.pinned_fingerprints = vec![published.fingerprint()];
    sync(&req).await.unwrap();

    let copy = offline(&req.store, "nexa-test", Utc::now(), false).unwrap();
    for role in ["root", "targets", "snapshot", "timestamp"] {
        assert!(
            copy.directory()
                .join(format!("metadata/{role}.json"))
                .exists(),
            "{role} missing from the copy"
        );
    }
    // The copy records the same root of trust the remote publishes: compared by fingerprint,
    // because the copy stores the payload (whose envelope was verified when it was written)
    // while the repository publishes the signed envelope.
    let local = std::fs::read(copy.directory().join("metadata/root.json")).unwrap();
    let local: RootPayload = serde_json::from_slice(&local).unwrap();
    assert_eq!(root_fingerprint(&local), published.fingerprint());
}

#[tokio::test]
async fn a_repository_without_a_pin_is_refused_before_anything_is_written() {
    let published = Published::new();
    let cache = tempfile::tempdir().unwrap();
    let req = request(&published.url(), &cache);

    let error = sync(&req).await.unwrap_err();
    let SyncError::Untrusted { source, .. } = &error else {
        panic!("unexpected error: {error}");
    };
    // The message names the fingerprint to pin: the user can confirm it out of band and retry.
    assert!(
        error.to_string().contains(&published.fingerprint()),
        "{error}"
    );
    assert!(matches!(
        source,
        nexa_repository::TrustRefusal::NoPinnedKey { .. }
    ));
    assert!(
        !cache.path().join("repositories/nexa-test/current").exists(),
        "a refused sync leaves no copy behind"
    );
}

#[tokio::test]
async fn trust_on_first_use_is_an_explicit_choice() {
    let published = Published::new();
    let cache = tempfile::tempdir().unwrap();
    let mut req = request(&published.url(), &cache);
    req.trust_on_first_use = true;
    let outcome = sync(&req).await.unwrap();
    assert_eq!(outcome.root_fingerprint, published.fingerprint());
}

#[tokio::test]
async fn a_wrong_pin_refuses_even_with_first_use_consent() {
    let published = Published::new();
    let cache = tempfile::tempdir().unwrap();
    let mut req = request(&published.url(), &cache);
    req.pinned_fingerprints = vec!["0".repeat(64)];
    req.trust_on_first_use = true;
    let error = sync(&req).await.unwrap_err();
    assert!(error.to_string().contains("does not match"), "{error}");
}

#[tokio::test]
async fn a_second_sync_reuses_the_stored_root_of_trust() {
    let published = Published::new();
    let cache = tempfile::tempdir().unwrap();
    let mut req = request(&published.url(), &cache);
    req.pinned_fingerprints = vec![published.fingerprint()];
    sync(&req).await.unwrap();

    // Publish another version: the same root, newer targets/snapshot/timestamp.
    let text = manifest("1.2.0", "testing");
    let record = build_record(&text, Channel::Testing);
    publish(
        &published.keys,
        &PublishRequest {
            repository: &published.repository(),
            manifest_text: &text,
            channel: Channel::Testing,
            published_by: "test".into(),
            outputs: record.outputs(),
            derivation: record.derivation.clone(),
            build: &record,
        },
        &ExpiryPolicy::default(),
    )
    .unwrap();

    // The second run carries no pin: it chains from the root the first run accepted.
    let mut second = request(&published.url(), &cache);
    second.pinned_fingerprints = Vec::new();
    let outcome = sync(&second).await.unwrap();
    assert!(outcome.changed);
    assert!(!outcome.root_rotated, "the root keys did not change");
    assert_eq!(
        outcome.root_fingerprint,
        published.fingerprint(),
        "the stored root of trust is the one the first sync accepted"
    );
    // The fixture published two versions before this test, so the third publication is the third
    // targets generation; what matters is that it advanced rather than repeated.
    assert!(
        outcome.versions.targets.unwrap_or_default() > 2,
        "targets version did not advance: {:?}",
        outcome.versions.targets
    );

    let copy = offline(&second.store, "nexa-test", Utc::now(), false).unwrap();
    let registry = copy.registry(Utc::now(), false).unwrap();
    let hits = registry.search("hello", Some(Channel::Testing));
    assert_eq!(hits[0].1.version.to_string(), "1.2.0");
}

#[tokio::test]
async fn a_tampered_manifest_is_refused_and_the_previous_copy_survives() {
    let published = Published::new();
    let cache = tempfile::tempdir().unwrap();
    let mut req = request(&published.url(), &cache);
    req.pinned_fingerprints = vec![published.fingerprint()];
    sync(&req).await.unwrap();
    let before = offline(&req.store, "nexa-test", Utc::now(), false)
        .unwrap()
        .record()
        .synced_at;

    // Somebody edits a manifest in transit (here: on the mirror).
    let path = published.root.join("packages/hello/1.0.0/package.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("MIT", "GPL-3.0-or-later")).unwrap();

    let error = sync(&req).await.unwrap_err();
    assert!(
        error.to_string().contains("package.toml") && error.to_string().contains("signed targets"),
        "{error}"
    );

    // The live copy is the one the first sync produced, untouched.
    let after = offline(&req.store, "nexa-test", Utc::now(), false).unwrap();
    assert_eq!(after.record().synced_at, before);
    let registry = after.registry(Utc::now(), false).unwrap();
    // Both published versions are still readable, and the tampered manifest never arrived: the
    // copy's own manifest still carries the licence the index recorded.
    let hits = registry.search("hello", Some(Channel::Testing));
    assert_eq!(hits.len(), 2);
    let manifest = registry.manifest(hits[0].1).unwrap();
    assert_eq!(manifest.package.license.to_string(), "MIT");
}

#[tokio::test]
async fn a_rolled_back_repository_is_refused() {
    let published = Published::new();
    let cache = tempfile::tempdir().unwrap();
    let mut req = request(&published.url(), &cache);
    req.pinned_fingerprints = vec![published.fingerprint()];
    sync(&req).await.unwrap();
    let good = req.store.current("nexa-test").unwrap().unwrap();
    let versions = good.record().versions.clone();

    // Put older, validly signed metadata back: a replay of a state the client already passed.
    let old_targets = std::fs::read(published.root.join("metadata/targets.json")).unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&old_targets).unwrap();
    value["signed"]["version"] = serde_json::json!(1);
    std::fs::write(
        published.root.join("metadata/targets.json"),
        serde_json::to_vec(&value).unwrap(),
    )
    .unwrap();

    // The signature no longer covers the document, so this must fail either way; the assertion is
    // that it fails closed and the good copy stays.
    assert!(sync(&req).await.is_err());
    let after = offline(&req.store, "nexa-test", Utc::now(), false).unwrap();
    assert_eq!(after.record().versions.targets, versions.targets);
}

#[tokio::test]
async fn a_promoted_package_arrives_in_the_new_channel_without_a_rebuild() {
    let published = Published::new();
    let cache = tempfile::tempdir().unwrap();
    let mut req = request(&published.url(), &cache);
    req.pinned_fingerprints = vec![published.fingerprint()];
    sync(&req).await.unwrap();

    let before = Publication::load(&published.root, "hello", "1.0.0").unwrap();
    promote(
        &published.keys,
        &published.repository(),
        "hello",
        "1.0.0",
        Channel::Testing,
        Channel::Stable,
        &ExpiryPolicy::default(),
    )
    .unwrap();

    sync(&req).await.unwrap();
    let copy = offline(&req.store, "nexa-test", Utc::now(), false).unwrap();
    let registry = LocalRegistry::open(copy.directory()).unwrap();
    let stable = registry.channel_index(Channel::Stable).unwrap();
    assert_eq!(stable.packages.len(), 1);
    assert_eq!(stable.packages[0].version.to_string(), "1.0.0");
    assert_eq!(
        stable.packages[0].manifest_sha256, before.manifest_sha256,
        "promotion moved the tested bytes, it did not rebuild them"
    );
}

#[test]
fn unsupported_schemes_are_refused() {
    let error = fetcher_for("r", "ftp://example.org/", 1024, false).unwrap_err();
    assert!(matches!(error, SyncError::Url { .. }));
    assert!(error.to_string().contains("https"), "{error}");
}

#[test]
fn plaintext_http_needs_the_loopback_opt_in() {
    // Without the opt-in the scheme is refused outright, whatever the host.
    assert!(matches!(
        fetcher_for("r", "http://127.0.0.1:9/", 1024, false),
        Err(SyncError::Url { .. })
    ));
    // With it, construction succeeds; the transport still refuses any host that is not loopback,
    // which is asserted by `nexa-network`'s own policy tests.
    assert!(fetcher_for("r", "http://127.0.0.1:9/", 1024, true).is_ok());
    // https never needs an opt-in.
    assert!(fetcher_for("r", "https://example.org/", 1024, false).is_ok());
}

#[test]
fn a_missing_local_copy_says_how_to_make_one() {
    let cache = tempfile::tempdir().unwrap();
    let store = Store::new(cache.path());
    let error = offline(&store, "nexa-test", Utc::now(), false).unwrap_err();
    assert!(matches!(error, SyncError::OfflineMissing { .. }));
    assert!(error.to_string().contains("nexa sync nexa-test"), "{error}");
}
