//! Profile manager behaviour against the in-memory backend.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use nexa_backend::model::{ProfileRef, Scope, StorePath};
use nexa_backend::testing::NullBackend;
use nexa_backend::{InstallRequest, PackageBackend};
use nexa_profiles::{Drift, ProfileLayout, ProfileManager};
use nexa_state::{OperationKind, Scope as StoreScope, StateStore};

fn layout() -> ProfileLayout {
    ProfileLayout::new("/home/test", "/home/test/.local/state/nexa")
}

fn store() -> StorePath {
    StorePath::parse("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-hello-2.12.1").unwrap()
}

#[tokio::test]
async fn reports_a_missing_profile_as_absent() {
    let backend = NullBackend::default();
    let state = StateStore::open_in_memory().unwrap();
    let manager = ProfileManager::new(&backend, &state, layout());
    let profile = ProfileRef::new("/home/test/.local/state/nexa/profiles/default", Scope::User);

    let status = manager.status(&profile).await.unwrap();
    assert!(!status.exists);
    assert!(status.packages.is_empty());
    assert!(status.current_generation.is_none());
}

#[tokio::test]
async fn reports_packages_and_the_active_generation() {
    let profile = ProfileRef::new("/home/test/.local/state/nexa/profiles/default", Scope::User);
    let backend = NullBackend::with_profile(&profile);
    backend
        .install(
            &InstallRequest {
                profile: profile.clone(),
                packages: vec![store()],
                keep_generations: None,
                atomic: true,
            },
            &(),
        )
        .await
        .unwrap();
    let state = StateStore::open_in_memory().unwrap();
    let manager = ProfileManager::new(&backend, &state, layout());

    let status = manager.status(&profile).await.unwrap();
    assert!(status.exists);
    assert_eq!(status.names().len(), 1);
    assert_eq!(status.current_generation, Some(2));
    assert_eq!(status.generations.first().map(|g| g.current), Some(true));
    assert!(!ProfileManager::is_system(&status));
}

#[tokio::test]
async fn reconciles_unrecorded_generations() {
    let profile = ProfileRef::new("/home/test/.local/state/nexa/profiles/default", Scope::User);
    let backend = NullBackend::with_profile(&profile);
    backend
        .install(
            &InstallRequest {
                profile: profile.clone(),
                packages: vec![store()],
                keep_generations: None,
                atomic: true,
            },
            &(),
        )
        .await
        .unwrap();
    let state = StateStore::open_in_memory().unwrap();
    let manager = ProfileManager::new(&backend, &state, layout());

    let report = manager.reconcile(&profile).await.unwrap();
    assert!(!report.is_clean());
    assert_eq!(report.missing_generations, vec![2, 1]);
    assert!(matches!(
        report.drift[0],
        Drift::UnrecordedGenerations { .. }
    ));
    assert!(report.drift[0].describe().contains("2 generation(s)"));

    // Record generation 2, then only generation 1 remains unknown - the state store is a cache
    // and reconciliation reports, it never deletes.
    let operation = state
        .begin_operation(OperationKind::Install, StoreScope::User, "{}", false)
        .unwrap();
    state
        .set_operation_profile(operation, &profile.path.display().to_string(), None)
        .unwrap();
    state
        .finish_operation_with_generation(
            operation,
            nexa_state::OperationStatus::Succeeded,
            None,
            Some(2),
        )
        .unwrap();

    let report = manager.reconcile(&profile).await.unwrap();
    assert_eq!(report.missing_generations, vec![1]);
}

#[tokio::test]
async fn an_absent_profile_needs_no_reconciliation() {
    let backend = NullBackend::default();
    let state = StateStore::open_in_memory().unwrap();
    let manager = ProfileManager::new(&backend, &state, layout());
    let profile = ProfileRef::new("/home/test/.local/state/nexa/profiles/default", Scope::User);

    let report = manager.reconcile(&profile).await.unwrap();
    assert!(report.is_clean());
    assert!(manager.note_generation(&profile).await.unwrap().is_none());
}

#[tokio::test]
async fn prepares_a_user_profile_directory() {
    let dir = tempfile::tempdir().unwrap();
    let state_dir = dir.path().join("state");
    let layout = ProfileLayout::new(dir.path(), &state_dir);
    let state = StateStore::open_in_memory().unwrap();
    let backend = NullBackend::default();
    let manager = ProfileManager::new(&backend, &state, layout);

    let profile = manager.prepare_user_profile("default").unwrap();
    assert_eq!(profile.scope, Scope::User);
    assert!(state_dir.join("profiles/default").is_dir());
    assert!(state_dir.join("profiles").is_dir());

    assert!(manager.prepare_user_profile("../escape").is_err());
}

#[test]
fn the_system_profile_is_recognised() {
    let status = nexa_profiles::ProfileStatus {
        path: nexa_profiles::SYSTEM_PROFILE.to_string(),
        scope: Scope::System,
        exists: true,
        packages: Vec::new(),
        generations: Vec::new(),
        current_generation: None,
    };
    assert!(ProfileManager::is_system(&status));

    let user = nexa_profiles::ProfileStatus {
        path: nexa_profiles::SYSTEM_PROFILE.to_string(),
        scope: Scope::User,
        ..status
    };
    assert!(!ProfileManager::is_system(&user));
}
