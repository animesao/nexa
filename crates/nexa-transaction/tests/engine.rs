//! Behavioural tests for the transaction engine.
//!
//! The backend is the in-memory `NullBackend` from `nexa-backend`, so these tests exercise the
//! real engine logic - ordering, build-before-apply, history recording, upgrade replacement,
//! staleness - without root, Nix or a store.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;

use nexa_backend::model::{ProfileRef, Scope, StorePath};
use nexa_backend::testing::NullBackend;
use nexa_backend::{DerivationSpec, InstallRequest, PackageBackend};
use nexa_manifest::Channel;
use nexa_resolver::{InstallReason, Plan, ResolvedNode, Step, SystemChange};
use nexa_state::{OperationKind, OperationStatus, StateStore};
use nexa_transaction::{Engine, ItemStatus, Options, RecipeSource, TransactionError};
use semver::Version;

const HELLO_OLD: &str = "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-hello-2.12.1";
const FIREFOX: &str = "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-firefox-128.0.0";

/// Recipes for whatever the plan names; `missing` makes a recipe unavailable.
struct Recipes {
    missing: Vec<String>,
}

impl RecipeSource for Recipes {
    fn recipe(&self, id: &str, _system: &str) -> Result<DerivationSpec, TransactionError> {
        if self.missing.iter().any(|missing| missing == id) {
            return Err(TransactionError::Recipe {
                id: id.to_string(),
                detail: "not in the fixture repository".into(),
            });
        }
        Ok(DerivationSpec {
            flake: "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7".into(),
            attribute: id.replace('-', "_"),
            locked_inputs: BTreeMap::new(),
            drv_path: None,
        })
    }
}

fn profile() -> ProfileRef {
    ProfileRef::new("/home/test/.local/state/nexa/profiles/default", Scope::User)
}

fn node(id: &str, version: &str) -> ResolvedNode {
    ResolvedNode {
        id: id.to_string(),
        version: Version::parse(version).unwrap(),
        manifest_path: format!("stable/{id}/{version}/package.toml"),
        repository: "nexa-official".into(),
        channel: "stable".into(),
        dependencies: Vec::new(),
        requested: true,
    }
}

fn install_plan(id: &str, version: &str) -> Plan {
    let mut plan = Plan::new(Channel::Stable, "x86_64-linux");
    plan.steps.push(Step::Change(SystemChange::Install {
        node: node(id, version),
        reason: InstallReason::Requested,
    }));
    plan
}

fn store(path: &str) -> StorePath {
    StorePath::parse(path).unwrap()
}

async fn seed(backend: &NullBackend, path: &str) {
    backend
        .install(
            &InstallRequest {
                profile: profile(),
                packages: vec![store(path)],
                keep_generations: None,
                atomic: true,
            },
            &(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn installs_a_package_and_records_history() {
    let backend = NullBackend::with_profile(&profile());
    let state = StateStore::open_in_memory().unwrap();
    let recipes = Recipes {
        missing: Vec::new(),
    };
    let engine = Engine::new(&backend, &state, profile(), &recipes);

    let execution = engine
        .apply(&install_plan("firefox", "128.0.0"), &Options::apply(), &())
        .await
        .unwrap();

    assert_eq!(execution.items.len(), 1);
    assert_eq!(execution.items[0].status, ItemStatus::Installed);
    assert!(execution.items[0].store_path.is_some());
    assert_eq!(execution.generation_before, Some(1));
    assert_eq!(execution.generation_after, Some(2));
    assert_eq!(execution.tally(), (1, 0, 0));

    let installed = backend.list_installed(&profile()).await.unwrap();
    assert_eq!(installed.len(), 1);

    let history = state.history(10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].kind, OperationKind::Install);
    assert_eq!(history[0].status, OperationStatus::Succeeded);
    assert_eq!(history[0].generation_after, Some(2));

    let stored = state.operation(execution.operation).unwrap();
    assert!(stored.plan_json.contains("firefox"));
    assert_eq!(stored.items.len(), 1);
    assert_eq!(stored.items[0].status, "installed");
}

#[tokio::test]
async fn a_failed_recipe_leaves_the_profile_untouched() {
    let backend = NullBackend::with_profile(&profile());
    let state = StateStore::open_in_memory().unwrap();
    let recipes = Recipes {
        missing: vec!["firefox".into()],
    };
    let engine = Engine::new(&backend, &state, profile(), &recipes);

    let error = engine
        .apply(&install_plan("firefox", "128.0.0"), &Options::apply(), &())
        .await
        .unwrap_err();

    assert!(matches!(error, TransactionError::Recipe { .. }));
    assert!(error.is_user_error());
    assert!(backend.list_installed(&profile()).await.unwrap().is_empty());

    let history = state.history(10).unwrap();
    assert_eq!(history[0].status, OperationStatus::Failed);
    assert_eq!(history[0].generation_after, None);
    let stored = state.operation(history[0].id).unwrap();
    assert_eq!(stored.items[0].status, "failed");
    assert!(stored.error.is_some());
}

#[tokio::test]
async fn a_failed_build_leaves_the_profile_untouched() {
    let backend = NullBackend::with_profile(&profile());
    backend.fail_next_build("builder ran out of disk");
    let state = StateStore::open_in_memory().unwrap();
    let recipes = Recipes {
        missing: Vec::new(),
    };
    let engine = Engine::new(&backend, &state, profile(), &recipes);

    let error = engine
        .apply(&install_plan("firefox", "128.0.0"), &Options::apply(), &())
        .await
        .unwrap_err();

    assert!(matches!(error, TransactionError::Backend(_)));
    assert!(backend.list_installed(&profile()).await.unwrap().is_empty());
    assert_eq!(backend.build_attempts(), 1);
    let history = state.history(10).unwrap();
    assert_eq!(history[0].status, OperationStatus::Failed);
    assert_eq!(history[0].generation_after, None);
    // A failed build must not look like a crashed process: the row is closed, not left
    // `running`, or every later `nexa doctor` would report an interrupted install.
    assert!(state.unfinished_operations().unwrap().is_empty());
}

#[tokio::test]
async fn a_dry_run_builds_nothing_and_changes_nothing() {
    let backend = NullBackend::with_profile(&profile());
    let state = StateStore::open_in_memory().unwrap();
    let recipes = Recipes {
        missing: Vec::new(),
    };
    let engine = Engine::new(&backend, &state, profile(), &recipes);

    let execution = engine
        .apply(
            &install_plan("firefox", "128.0.0"),
            &Options::dry_run(),
            &(),
        )
        .await
        .unwrap();

    assert!(execution.dry_run);
    assert_eq!(execution.items[0].status, ItemStatus::Planned);
    assert!(execution.profile_untouched());
    assert_eq!(execution.generation_after, None);
    assert_eq!(backend.build_attempts(), 0);
    assert!(backend.list_installed(&profile()).await.unwrap().is_empty());
    assert!(state.history(10).unwrap()[0].dry_run);
}

#[tokio::test]
async fn an_upgrade_replaces_the_old_store_path() {
    let backend = NullBackend::with_profile(&profile());
    seed(&backend, HELLO_OLD).await;

    let state = StateStore::open_in_memory().unwrap();
    let recipes = Recipes {
        missing: Vec::new(),
    };
    let engine = Engine::new(&backend, &state, profile(), &recipes);

    let mut plan = Plan::new(Channel::Stable, "x86_64-linux");
    plan.steps.push(Step::Change(SystemChange::Upgrade {
        id: "hello".into(),
        from: Version::parse("2.12.1").unwrap(),
        to: Version::parse("2.13.0").unwrap(),
        node: node("hello", "2.13.0"),
    }));

    let execution = engine.apply(&plan, &Options::apply(), &()).await.unwrap();
    assert_eq!(execution.items[0].status, ItemStatus::Upgraded);

    // Exactly one copy of `hello` must remain, and it must be the freshly built path.
    let installed = backend.list_installed(&profile()).await.unwrap();
    let paths: Vec<String> = installed
        .iter()
        .filter_map(|package| package.store_path.as_ref().map(ToString::to_string))
        .collect();
    assert_eq!(paths.len(), 1, "profile holds {paths:?}");
    assert_ne!(
        paths[0], HELLO_OLD,
        "the superseded generation path must be gone"
    );
    assert!(paths[0].contains("hello"));
    assert_eq!(state.history(10).unwrap()[0].kind, OperationKind::Upgrade);
}

#[tokio::test]
async fn a_stale_removal_is_refused() {
    let backend = NullBackend::with_profile(&profile());
    let state = StateStore::open_in_memory().unwrap();
    let recipes = Recipes {
        missing: Vec::new(),
    };
    let engine = Engine::new(&backend, &state, profile(), &recipes);

    let mut plan = Plan::new(Channel::Stable, "x86_64-linux");
    plan.steps.push(Step::Change(SystemChange::Remove {
        id: "firefox".into(),
        version: Version::parse("128.0.0").unwrap(),
    }));

    let error = engine
        .apply(&plan, &Options::apply(), &())
        .await
        .unwrap_err();
    assert!(matches!(error, TransactionError::StalePlan { .. }));
    assert!(error.is_user_error());
    assert_eq!(
        state.history(10).unwrap()[0].status,
        OperationStatus::Failed
    );
}

#[tokio::test]
async fn keeping_a_package_produces_no_profile_change() {
    let backend = NullBackend::with_profile(&profile());
    let state = StateStore::open_in_memory().unwrap();
    let recipes = Recipes {
        missing: Vec::new(),
    };
    let engine = Engine::new(&backend, &state, profile(), &recipes);

    let mut plan = Plan::new(Channel::Stable, "x86_64-linux");
    plan.steps.push(Step::Change(SystemChange::Keep {
        id: "firefox".into(),
        version: Version::parse("128.0.0").unwrap(),
        reason: InstallReason::Requested,
    }));

    let execution = engine.apply(&plan, &Options::apply(), &()).await.unwrap();
    assert_eq!(execution.items[0].status, ItemStatus::Kept);
    assert!(execution.profile_untouched());
    assert_eq!(backend.build_attempts(), 0);
}

#[tokio::test]
async fn an_empty_plan_does_nothing_but_is_recorded() {
    let backend = NullBackend::with_profile(&profile());
    let state = StateStore::open_in_memory().unwrap();
    let recipes = Recipes {
        missing: Vec::new(),
    };
    let engine = Engine::new(&backend, &state, profile(), &recipes);

    let execution = engine
        .apply(&Plan::default(), &Options::apply(), &())
        .await
        .unwrap();
    assert!(execution.items.is_empty());
    assert_eq!(execution.generation_after, None);
    assert_eq!(state.history(10).unwrap().len(), 1);
}

#[tokio::test]
async fn removing_an_installed_package_updates_the_profile() {
    let backend = NullBackend::with_profile(&profile());
    seed(&backend, FIREFOX).await;

    let state = StateStore::open_in_memory().unwrap();
    let recipes = Recipes {
        missing: Vec::new(),
    };
    let engine = Engine::new(&backend, &state, profile(), &recipes);

    let mut plan = Plan::new(Channel::Stable, "x86_64-linux");
    plan.steps.push(Step::Change(SystemChange::Remove {
        id: "firefox".into(),
        version: Version::parse("128.0.0").unwrap(),
    }));

    let execution = engine.apply(&plan, &Options::apply(), &()).await.unwrap();
    assert_eq!(execution.items[0].status, ItemStatus::Removed);
    assert!(backend.list_installed(&profile()).await.unwrap().is_empty());
    assert!(execution.generation_after.is_some());
}
