//! Execution and recording, against a backend that is a script.
//!
//! The point of these tests is the property the brief is strict about: a backend that exits zero
//! has not installed anything until its own listing says so, and an outcome Nexa cannot check is
//! recorded as ambiguous rather than as success.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use nexa_backend::{
    BackendError, Capabilities, Capability, HealthReport, ProgressSink, SystemBackend,
    SystemOutcome, SystemPackage, SystemRequest,
};
use nexa_exec::{
    Confirm, OutcomeStatus, PackagePresence, Plan, PlanAction, PlannedChange, Reported, Scripted,
    Sequence, concluded, execute, matches_identifier, presence, record_failure, record_outcome,
};
use nexa_state::{OperationStatus, StateStore};

/// A backend whose answer is decided by the test.
struct FakeBackend {
    name: &'static str,
    /// What the change call returns: `Ok(true)` for "applied", `Ok(false)` for "unchanged",
    /// `Err(stderr)` for a refusal. The message is kept rather than the error because
    /// [`BackendError`] is not `Clone` and this fixture is shared through `&self`.
    outcome: Result<bool, String>,
    calls: Arc<AtomicUsize>,
}

impl FakeBackend {
    fn applying(name: &'static str) -> Self {
        Self {
            name,
            outcome: Ok(true),
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn refusing(name: &'static str, why: &str) -> Self {
        Self {
            name,
            outcome: Err(why.to_string()),
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn reporting_no_change(name: &'static str) -> Self {
        Self {
            name,
            outcome: Ok(false),
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }
}

#[async_trait]
impl SystemBackend for FakeBackend {
    fn name(&self) -> &'static str {
        self.name
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::from_iter_caps([Capability::PackageInstall, Capability::PackageRemove])
    }

    async fn detect(&self) -> Result<(), BackendError> {
        Ok(())
    }

    async fn health_check(&self) -> Result<HealthReport, BackendError> {
        Ok(HealthReport {
            backend: self.name.to_string(),
            usable: true,
            version: Some("1.0".into()),
            locked: false,
            privileged: true,
            problems: Vec::new(),
        })
    }

    async fn search(&self, _query: &str) -> Result<Vec<SystemPackage>, BackendError> {
        Ok(Vec::new())
    }

    async fn info(&self, name: &str) -> Result<SystemPackage, BackendError> {
        Ok(SystemPackage::named(name))
    }

    async fn list_installed(&self) -> Result<Vec<SystemPackage>, BackendError> {
        Ok(Vec::new())
    }

    async fn install(
        &self,
        request: &SystemRequest,
        _sink: &dyn ProgressSink,
    ) -> Result<SystemOutcome, BackendError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match &self.outcome {
            Ok(applied) => Ok(SystemOutcome {
                installed: if *applied {
                    request.packages.clone()
                } else {
                    Vec::new()
                },
                applied: *applied,
                ..SystemOutcome::empty()
            }),
            Err(why) => Err(refusal(self.name, why)),
        }
    }

    async fn remove(
        &self,
        request: &SystemRequest,
        _sink: &dyn ProgressSink,
    ) -> Result<SystemOutcome, BackendError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match &self.outcome {
            Ok(applied) => Ok(SystemOutcome {
                removed: if *applied {
                    request.packages.clone()
                } else {
                    Vec::new()
                },
                applied: *applied,
                ..SystemOutcome::empty()
            }),
            Err(why) => Err(refusal(self.name, why)),
        }
    }

    async fn upgrade(
        &self,
        request: &SystemRequest,
        sink: &dyn ProgressSink,
    ) -> Result<SystemOutcome, BackendError> {
        // An upgrade of one named package is an install of the newer version, for the fixture.
        self.install(request, sink).await
    }

    async fn verify(&self, _packages: &[String]) -> Result<Vec<String>, BackendError> {
        Ok(Vec::new())
    }

    async fn refresh_metadata(&self) -> Result<(), BackendError> {
        Ok(())
    }
}

impl std::fmt::Debug for FakeBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `calls` is the observable the tests assert on and printing it is the useful part;
        // `outcome` is not `Debug`-able in a readable way and would drown the line.
        f.debug_struct("FakeBackend")
            .field("name", &self.name)
            .field("calls", &self.calls)
            .finish_non_exhaustive()
    }
}

/// The error a refusing fixture returns.
fn refusal(backend: &str, stderr: &str) -> BackendError {
    BackendError::CommandFailed {
        program: backend.to_string(),
        args: vec!["install".into()],
        code: 100,
        stderr: stderr.to_string(),
    }
}

fn plan(action: PlanAction, backend: &str) -> Plan {
    Plan {
        changes: vec![PlannedChange {
            package: "hello".into(),
            version: "2.0.0".into(),
            identifier: "hello".into(),
            backend: backend.into(),
            variant: "debian".into(),
            kind: "native".into(),
            action,
            source: format!("hello from {backend}"),
            command: format!("{backend} install hello"),
        }],
        backends: vec![backend.into()],
        required: vec![Capability::PackageInstall],
        needs_privilege: true,
        dry_run: false,
        rejected: Vec::new(),
        warnings: Vec::new(),
        verification: "checked".into(),
    }
}

fn store() -> (tempfile::TempDir, StateStore) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = StateStore::open(dir.path().join("state.db")).expect("open");
    (dir, store)
}

#[tokio::test]
async fn an_install_the_backend_confirms_is_installed() {
    // Asked twice: absent before the change, present after. Presence alone would not prove
    // anything — the transition is the evidence.
    let lister = Sequence::new(&[&[], &["hello"]]);
    let backend = FakeBackend::applying("apt");
    let outcome = execute(&plan(PlanAction::Install, "apt"), &backend, &lister, &())
        .await
        .expect("executes");
    assert_eq!(outcome.status(), OutcomeStatus::Confirmed);
    assert!(outcome.all_confirmed);
    assert!(!outcome.any_ambiguous);
    let step = &outcome.steps[0];
    assert_eq!(step.status, OutcomeStatus::Confirmed);
    assert!(matches!(step.reported, Reported::Changed { .. }));
}

#[tokio::test]
async fn an_install_the_backend_did_not_make_appear_is_not_a_success() {
    // The manager exited zero and the package never showed up: the exact case the brief names.
    let lister = Sequence::new(&[&[], &[]]);
    let backend = FakeBackend::applying("apt");
    let outcome = execute(&plan(PlanAction::Install, "apt"), &backend, &lister, &())
        .await
        .expect("executes");
    assert_eq!(outcome.status(), OutcomeStatus::Ambiguous);
    assert_eq!(outcome.steps[0].status, OutcomeStatus::NotConfirmed);
    assert!(!outcome.all_confirmed);
    assert!(!outcome.status().is_success());
    assert!(
        outcome.summary().contains("not confirmed"),
        "{}",
        outcome.summary()
    );
    assert_eq!(
        outcome.steps[0].status.item_status(PlanAction::Install),
        "ambiguous"
    );
}

#[tokio::test]
async fn a_backend_that_cannot_be_asked_afterwards_leaves_the_outcome_ambiguous() {
    let lister = Scripted::failing("database locked");
    let backend = FakeBackend::applying("apt");
    let outcome = execute(&plan(PlanAction::Install, "apt"), &backend, &lister, &())
        .await
        .expect("executes");
    assert_eq!(outcome.status(), OutcomeStatus::Ambiguous);
    assert_eq!(outcome.steps[0].status, OutcomeStatus::Ambiguous);
    assert_eq!(outcome.steps[0].observed.as_str(), "unknown");
}

#[tokio::test]
async fn a_backend_refusal_is_a_failed_step() {
    let lister = Sequence::new(&[&[], &[]]);
    let backend = FakeBackend::refusing("apt", "E: unable to locate package hello");
    let outcome = execute(&plan(PlanAction::Install, "apt"), &backend, &lister, &())
        .await
        .expect("executes");
    assert_eq!(outcome.status(), OutcomeStatus::Failed);
    assert_eq!(outcome.steps[0].status, OutcomeStatus::Failed);
    match &outcome.steps[0].reported {
        Reported::Failed { why } => assert!(why.contains("unable to locate"), "{why}"),
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[tokio::test]
async fn a_manager_that_failed_but_did_the_work_is_ambiguous_not_success() {
    // apt can exit non-zero after dpkg has already unpacked the package. Nexa must not overrule
    // the manager's own verdict, and must not discard the observation either.
    let lister = Sequence::new(&[&[], &["hello"]]);
    let backend = FakeBackend::refusing("apt", "E: sub-process dpkg returned an error code (1)");
    let outcome = execute(&plan(PlanAction::Install, "apt"), &backend, &lister, &())
        .await
        .expect("executes");
    assert_eq!(outcome.status(), OutcomeStatus::Ambiguous);
    assert_eq!(outcome.steps[0].observed.as_str(), "present");
}

#[tokio::test]
async fn a_removal_the_backend_confirms_is_removed() {
    // Present before, gone after.
    let lister = Sequence::new(&[&["hello"], &[]]);
    let backend = FakeBackend::applying("apt");
    let outcome = execute(&plan(PlanAction::Remove, "apt"), &backend, &lister, &())
        .await
        .expect("executes");
    assert_eq!(outcome.status(), OutcomeStatus::Confirmed);
    assert_eq!(
        outcome.steps[0].status.item_status(PlanAction::Remove),
        "removed"
    );
}

#[tokio::test]
async fn a_removal_that_does_not_remove_is_not_confirmed() {
    let lister = Sequence::new(&[&["hello"], &["hello"]]);
    let backend = FakeBackend::applying("apt");
    let outcome = execute(&plan(PlanAction::Remove, "apt"), &backend, &lister, &())
        .await
        .expect("executes");
    assert_eq!(outcome.steps[0].status, OutcomeStatus::NotConfirmed);
}

#[tokio::test]
async fn a_dry_run_never_asks_the_backend_to_change_anything() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut backend = FakeBackend::applying("apt");
    backend.calls = Arc::clone(&calls);
    let mut dry = plan(PlanAction::Install, "apt");
    dry.dry_run = true;
    let lister = Sequence::new(&[&[]]);
    let outcome = execute(&dry, &backend, &lister, &())
        .await
        .expect("executes");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "the backend was asked to change something"
    );
    assert_eq!(outcome.steps[0].status, OutcomeStatus::Planned);
    assert!(matches!(outcome.steps[0].reported, Reported::NotRun));
}

#[tokio::test]
async fn an_install_of_something_already_present_is_not_reported_as_a_new_install() {
    // apt says "already the newest version" and exits zero. The package was there before and is
    // there after: nothing this run did was confirmed, and calling it installed would invent an
    // event.
    let lister = Sequence::new(&[&["hello"], &["hello"]]);
    let backend = FakeBackend::reporting_no_change("apt");
    let outcome = execute(&plan(PlanAction::Install, "apt"), &backend, &lister, &())
        .await
        .expect("executes");
    assert_eq!(outcome.steps[0].status, OutcomeStatus::NotConfirmed);
    assert_eq!(outcome.steps[0].observed.as_str(), "present");
}

#[tokio::test]
async fn a_backend_that_reports_no_change_is_not_a_confirmation() {
    let lister = Sequence::new(&[&[], &[]]);
    let backend = FakeBackend::reporting_no_change("apt");
    let outcome = execute(&plan(PlanAction::Install, "apt"), &backend, &lister, &())
        .await
        .expect("executes");
    assert!(matches!(outcome.steps[0].reported, Reported::Unchanged));
    assert_eq!(outcome.steps[0].status, OutcomeStatus::NotConfirmed);
}

#[tokio::test]
async fn a_plan_for_a_different_backend_than_the_one_handed_in_is_refused() {
    let lister = Scripted::with(&[]);
    let backend = FakeBackend::applying("apt");
    let error = execute(&plan(PlanAction::Install, "dnf"), &backend, &lister, &())
        .await
        .expect_err("the plan names dnf");
    assert!(error.to_string().contains("dnf"), "{error}");
}

#[test]
fn confirmation_compares_names_the_way_managers_print_them() {
    let package = |name: &str| SystemPackage::named(name);
    assert!(matches_identifier(&package("firefox-esr"), "firefox-esr"));
    assert!(matches_identifier(&package("libfoo:amd64"), "libfoo"));
    assert!(!matches_identifier(&package("firefox-esr"), "firefox"));
    assert!(!matches_identifier(&package("firefox"), "firefox-esr"));
    assert!(!matches_identifier(&package("Firefox"), "firefox"));
}

#[tokio::test]
async fn presence_distinguishes_absent_from_unanswerable() {
    let absent = presence(&Scripted::with(&["nginx"]), "apt", "hello")
        .await
        .expect("answered");
    assert_eq!(absent.as_str(), "absent");
    assert!(
        presence(&Scripted::failing("locked"), "apt", "hello")
            .await
            .is_err(),
        "an unanswerable question must not look like an answer"
    );
}

#[tokio::test]
async fn a_confirmed_install_is_recorded_as_a_succeeded_operation_that_owns_the_package() {
    let (_dir, store) = store();
    let lister = Sequence::new(&[&[], &["hello"]]);
    let backend = FakeBackend::applying("apt");
    let plan = plan(PlanAction::Install, "apt");
    let outcome = execute(&plan, &backend, &lister, &())
        .await
        .expect("executes");
    let recorded = record_outcome(&store, &plan, &outcome).expect("records");
    assert_eq!(recorded.status, OperationStatus::Succeeded);

    let operation = store.operation(recorded.operation).expect("stored");
    assert_eq!(operation.items.len(), 1);
    assert_eq!(operation.items[0].backend.as_deref(), Some("apt"));
    assert_eq!(operation.items[0].status, "installed");

    // And the ledger now knows who owns it.
    let records = store.install_records().expect("records");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].backend, "apt");
    assert_eq!(records[0].package, "hello");
}

#[tokio::test]
async fn an_unconfirmed_install_is_recorded_as_ambiguous_and_owns_nothing() {
    let (_dir, store) = store();
    let lister = Sequence::new(&[&[], &[]]);
    let backend = FakeBackend::applying("apt");
    let plan = plan(PlanAction::Install, "apt");
    let outcome = execute(&plan, &backend, &lister, &())
        .await
        .expect("executes");
    let recorded = record_outcome(&store, &plan, &outcome).expect("records");
    assert_eq!(recorded.status, OperationStatus::Ambiguous);

    let operation = store.operation(recorded.operation).expect("stored");
    assert_eq!(operation.items[0].status, "ambiguous");
    assert!(
        operation
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("nexa verify"),
        "{:?}",
        operation.error
    );
    // Ownership requires a *succeeded* install, so this package stays somebody else's.
    assert!(store.install_records().expect("records").is_empty());
}

#[tokio::test]
async fn a_failure_before_the_backend_was_asked_is_still_recorded() {
    let (_dir, store) = store();
    let plan = plan(PlanAction::Install, "apt");
    let recorded =
        record_failure(&store, &plan, "apt needs root on this machine").expect("records");
    assert_eq!(recorded.status, OperationStatus::Failed);
    let operation = store.operation(recorded.operation).expect("stored");
    assert_eq!(operation.entry.kind.to_string(), "install");
    assert_eq!(operation.entry.scope.to_string(), "system");
    assert_eq!(operation.items[0].status, "failed");
    assert!(
        operation.items[0]
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("needs root")
    );
    assert!(store.install_records().expect("records").is_empty());
}

#[tokio::test]
async fn a_dry_run_is_recorded_as_a_dry_run() {
    let (_dir, store) = store();
    let lister = Sequence::new(&[&[]]);
    let backend = FakeBackend::applying("apt");
    let mut plan = plan(PlanAction::Install, "apt");
    plan.dry_run = true;
    let outcome = execute(&plan, &backend, &lister, &())
        .await
        .expect("executes");
    let recorded = record_outcome(&store, &plan, &outcome).expect("records");
    let operation = store.operation(recorded.operation).expect("stored");
    assert!(operation.entry.dry_run);
    assert_eq!(operation.items[0].status, "planned");
    assert!(store.install_records().expect("records").is_empty());
}

#[tokio::test]
async fn a_user_scoped_change_is_recorded_as_a_user_operation() {
    let (_dir, store) = store();
    let lister = Sequence::new(&[&[], &["hello"]]);
    let backend = FakeBackend::applying("flatpak");
    let mut plan = plan(PlanAction::Install, "flatpak");
    plan.needs_privilege = false;
    let outcome = execute(&plan, &backend, &lister, &())
        .await
        .expect("executes");
    let recorded = record_outcome(&store, &plan, &outcome).expect("records");
    let operation = store.operation(recorded.operation).expect("stored");
    assert_eq!(operation.entry.scope.to_string(), "user");
}

#[test]
fn a_removal_plan_is_recorded_as_a_remove_operation() {
    let (_dir, store) = store();
    let plan = plan(PlanAction::Remove, "apt");
    let recorded = record_failure(&store, &plan, "not installed").expect("records");
    let operation = store.operation(recorded.operation).expect("stored");
    assert_eq!(operation.entry.kind.to_string(), "remove");
}

#[test]
fn the_confirm_description_names_what_must_change() {
    let present = Confirm::Present {
        backend: "apt".into(),
        identifier: "hello".into(),
    };
    assert!(present.describe().contains("must appear"));
    let absent = Confirm::Absent {
        backend: "apt".into(),
        identifier: "hello".into(),
    };
    assert!(absent.describe().contains("must be gone"));
    let unknown = PackagePresence::Unknown {
        why: "locked".to_string(),
    };
    assert_eq!(concluded(&present, &unknown), None);
}
