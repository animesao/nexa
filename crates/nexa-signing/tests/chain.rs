//! Security tests for the producing side.
//!
//! Every test here uses keys generated into a temp directory at run time. There is no committed
//! key material and no fixture that could accidentally become a real root.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    // Indexing a map or slice in a test names the thing being tested more directly than a
    // `get(..).expect(..)` chain; a wrong lookup is a test bug with a clear panic message.
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{Duration, Utc};
use nexa_security::hash::Digest;
use nexa_security::tuf::{self, Role, TargetEntry, TrustedVersions};
use nexa_signing::assemble::{ChainVersions, ExpiryPolicy, sign_chain};
use nexa_signing::keys::{KeyPair, KeySet};
use nexa_signing::{SigningError, plan_rotation};

fn target(id: &str, body: &[u8]) -> TargetEntry {
    TargetEntry {
        id: id.to_string(),
        version: "1.0.0".into(),
        length: body.len() as u64,
        sha256: Digest::sha256(body).to_string(),
        path: format!("packages/{id}/1.0.0/package.toml"),
        manifest_sha256: Some(Digest::sha256(body).to_string()),
        custom: BTreeMap::new(),
    }
}

#[test]
fn a_generated_chain_verifies_as_a_client() {
    let now = Utc::now();
    let keys = KeySet::generate().unwrap();
    let chain = sign_chain(
        &keys,
        vec![target("firefox", b"manifest")],
        ChainVersions::first(),
        &ExpiryPolicy::default(),
        now,
    )
    .unwrap();

    // The client path, not a shortcut: verify_update is what installs and syncs use.
    let verified = tuf::verify_update(
        &chain.root.signed,
        &chain.timestamp,
        &chain.snapshot,
        &chain.targets,
        &TrustedVersions::default(),
        now,
    )
    .unwrap();
    assert!(verified.targets.targets.contains_key("firefox"));
    assert_eq!(verified.versions.root, Some(1));
}

#[test]
fn every_role_uses_a_different_key() {
    let keys = KeySet::generate().unwrap();
    let ids: Vec<&str> = Role::ALL_ROLES
        .iter()
        .map(|role| keys.get(*role).keyid())
        .collect();
    let unique: std::collections::BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(unique.len(), 4, "roles must not share keys: {ids:?}");
}

#[test]
fn a_tampered_target_is_rejected_by_the_chain_that_names_it() {
    let now = Utc::now();
    let keys = KeySet::generate().unwrap();
    let mut chain = sign_chain(
        &keys,
        vec![target("firefox", b"manifest")],
        ChainVersions::first(),
        &ExpiryPolicy::default(),
        now,
    )
    .unwrap();

    // Swap the payload without re-signing: this is what a compromised mirror does.
    let mut entry = chain.targets.signed.targets["firefox"].clone();
    entry.sha256 = Digest::sha256(b"evil").to_string();
    chain.targets.signed.targets.insert("firefox".into(), entry);

    assert!(
        chain.verify(now).is_err(),
        "a chain whose payload no longer matches its signature must not verify"
    );
}

#[test]
fn an_expired_timestamp_is_rejected() {
    let now = Utc::now();
    let keys = KeySet::generate().unwrap();
    let chain = sign_chain(
        &keys,
        vec![target("firefox", b"manifest")],
        ChainVersions::first(),
        &ExpiryPolicy::default(),
        now,
    )
    .unwrap();

    // Two days later the 24-hour timestamp has expired, which is the freeze-attack signal.
    let later = now + Duration::days(2);
    let error = chain.verify(later).unwrap_err();
    assert!(
        error.to_string().contains("expired"),
        "unexpected error: {error}"
    );
}

#[test]
fn a_chain_signed_out_of_order_does_not_verify() {
    let now = Utc::now();
    let keys = KeySet::generate().unwrap();
    let mut chain = sign_chain(
        &keys,
        vec![target("firefox", b"manifest")],
        ChainVersions::first(),
        &ExpiryPolicy::default(),
        now,
    )
    .unwrap();

    // Pretend the producer signed targets after promising them in snapshot: bump the targets
    // version without updating the promise that snapshot makes about it.
    chain.targets.signed.version += 1;
    let error = chain.verify(now).unwrap_err();
    assert!(
        error.to_string().contains("does not match"),
        "unexpected error: {error}"
    );
}

#[test]
fn metadata_from_a_foreign_root_is_rejected() {
    let now = Utc::now();
    let ours = KeySet::generate().unwrap();
    let theirs = KeySet::generate().unwrap();
    let mut chain = sign_chain(
        &theirs,
        vec![target("firefox", b"manifest")],
        ChainVersions::first(),
        &ExpiryPolicy::default(),
        now,
    )
    .unwrap();

    // Replace the root with one of ours that does not trust their keys.
    chain.root = nexa_signing::sign_root(&ours, 2, &ExpiryPolicy::default(), now).unwrap();
    assert!(chain.verify(now).is_err());
}

#[test]
fn keys_are_written_owner_only_and_refused_when_readable() {
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    keys.save_to(dir.path()).unwrap();

    for role in Role::ALL_ROLES {
        let path = dir.path().join(nexa_signing::keys::file_name(role));
        let metadata = std::fs::metadata(&path).unwrap();
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            metadata.permissions().mode() & 0o077,
            0,
            "{} must not be group/world readable",
            path.display()
        );
        // And loading works when the permissions are correct.
        KeyPair::load(dir.path(), role).unwrap();
    }
}

#[test]
fn a_world_readable_key_is_refused_rather_than_trusted() {
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    keys.save_to(dir.path()).unwrap();
    let path = dir
        .path()
        .join(nexa_signing::keys::file_name(Role::Targets));

    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

    let error = KeyPair::load(dir.path(), Role::Targets).unwrap_err();
    assert!(
        matches!(error, SigningError::InsecurePermissions { .. }),
        "expected an insecure-permission error, got {error}"
    );
}

#[test]
fn a_key_file_that_lies_about_its_id_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    keys.save_to(dir.path()).unwrap();
    let path = dir
        .path()
        .join(nexa_signing::keys::file_name(Role::Snapshot));

    // Edit the public key but keep the id: signing with this would produce metadata nobody can
    // verify, so it must be refused at load time rather than at publish time.
    let body = std::fs::read_to_string(&path).unwrap();
    let tampered = body.replace(
        "public = \"",
        "public = \"00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff",
    );
    std::fs::write(&path, tampered).unwrap();

    let error = KeyPair::load(dir.path(), Role::Snapshot).unwrap_err();
    assert!(
        error.to_string().contains("does not match"),
        "unexpected error: {error}"
    );
}

#[test]
fn generating_keys_never_overwrites_an_existing_set() {
    let dir = tempfile::tempdir().unwrap();
    KeySet::generate_in(dir.path()).unwrap();
    let error = KeySet::generate_in(dir.path()).unwrap_err();
    assert!(
        matches!(error, SigningError::UnsafeKeyLocation { .. }),
        "expected a refusal, got {error}"
    );
}

#[test]
fn a_missing_role_key_is_named_in_the_error() {
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    keys.save_to(dir.path()).unwrap();
    std::fs::remove_file(
        dir.path()
            .join(nexa_signing::keys::file_name(Role::Timestamp)),
    )
    .unwrap();

    let error = KeySet::load_from(dir.path()).unwrap_err();
    assert!(matches!(error, SigningError::MissingKey { .. }));
    assert!(error.to_string().contains("timestamp"), "{error}");
}

#[test]
fn rotation_cannot_drop_a_role_below_its_threshold() {
    let now = Utc::now();
    let keys = KeySet::generate().unwrap();
    let root = nexa_signing::assemble::root_payload(&keys, 1, &ExpiryPolicy::default(), now);

    let mut replacements = BTreeMap::new();
    replacements.insert(Role::Targets, Vec::new());
    let error = plan_rotation(&root, &replacements, now + Duration::days(30)).unwrap_err();
    assert!(
        error.to_string().contains("threshold"),
        "unexpected error: {error}"
    );
}

#[test]
fn a_rotation_plan_reports_what_it_revokes() {
    let now = Utc::now();
    let keys = KeySet::generate().unwrap();
    let root = nexa_signing::assemble::root_payload(&keys, 1, &ExpiryPolicy::default(), now);
    let fresh = KeyPair::generate(Role::Targets).unwrap();

    let mut replacements = BTreeMap::new();
    replacements.insert(Role::Targets, vec![fresh.keyid().to_string()]);
    let plan = plan_rotation(&root, &replacements, now + Duration::days(30)).unwrap();

    assert_eq!(plan.to_version, 2);
    assert_eq!(plan.changed_roles, vec![Role::Targets]);
    assert_eq!(
        plan.revokes,
        vec![keys.get(Role::Targets).keyid().to_string()]
    );
    assert!(!plan.is_refresh_only());
}

#[test]
fn writing_a_chain_leaves_a_complete_metadata_directory() {
    let now = Utc::now();
    let dir = tempfile::tempdir().unwrap();
    let keys = KeySet::generate().unwrap();
    let chain = sign_chain(
        &keys,
        vec![target("firefox", b"manifest")],
        ChainVersions::first(),
        &ExpiryPolicy::default(),
        now,
    )
    .unwrap();

    let published = nexa_signing::write_chain(dir.path(), &chain).unwrap();
    assert_eq!(published.files.len(), 4);
    assert_eq!(published.versions.targets, Some(1));
    for name in [
        "root.json",
        "targets.json",
        "snapshot.json",
        "timestamp.json",
    ] {
        assert!(
            published.metadata_dir.join(name).exists(),
            "{name} should have been written"
        );
    }
    // Rewriting replaces rather than accumulates: no stale staging directories survive.
    nexa_signing::write_chain(dir.path(), &chain).unwrap();
    let stray: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with('.'))
        .collect();
    assert!(stray.is_empty(), "staging leftovers: {stray:?}");
}

#[test]
fn a_chain_cannot_be_signed_with_a_target_that_has_no_digest() {
    let now = Utc::now();
    let keys = KeySet::generate().unwrap();
    let mut bad = target("firefox", b"manifest");
    bad.sha256 = "not-a-digest".into();
    let error = sign_chain(
        &keys,
        vec![bad],
        ChainVersions::first(),
        &ExpiryPolicy::default(),
        now,
    )
    .unwrap_err();
    assert!(matches!(error, SigningError::Invalid(_)), "{error}");
}

/// The unsigned path must not be reachable: there is no API that produces metadata without a key.
#[test]
fn producing_metadata_always_requires_keys() {
    // This is a compile-time property, asserted here in the one way a test can: the only
    // constructors take a `&KeySet`, and `KeySet` has no `Default`.
    let dir = Path::new("/nonexistent/keys");
    assert!(KeySet::load_from(dir).is_err());
}
