//! Writing what happened into the ledger, including the parts that did not work.
//!
//! Two properties matter more than the schema:
//!
//! - **A failed or ambiguous attempt is recorded too.** An operation row that only exists when
//!   things go well is a ledger that lies by omission, and `nexa doctor` cannot report an open
//!   operation that was never written.
//! - **The row is closed exactly once, in every path.** `record_outcome` and `record_failure` each
//!   write the row and finish it; there is no code path that opens a row and returns without
//!   either finishing it or handing it to a caller that must.

use nexa_state::{OperationItem, OperationKind, OperationStatus, Scope, StateError, StateStore};

use crate::execute::{Outcome, OutcomeStatus};
use crate::plan::{Plan, PlanAction};

/// What was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recorded {
    /// The operation id.
    pub operation: i64,
    /// The status the row was closed with.
    pub status: OperationStatus,
}

/// Which operation kind a plan is.
#[must_use]
pub fn kind_of(plan: &Plan) -> OperationKind {
    match plan.changes.first().map(|change| change.action) {
        Some(PlanAction::Remove) => OperationKind::Remove,
        Some(PlanAction::Upgrade) => OperationKind::Upgrade,
        _ => OperationKind::Install,
    }
}

/// The scope a plan runs in.
///
/// A change that needs root is a system change; one that does not (a Flatpak installed for the
/// current user, a snap) is a user change. The distinction is what `nexa history` groups by, so
/// getting it wrong would mislabel an operation in every listing.
#[must_use]
pub fn scope_of(plan: &Plan) -> Scope {
    if plan.needs_privilege {
        Scope::System
    } else {
        Scope::User
    }
}

fn plan_json(plan: &Plan) -> String {
    serde_json::to_string(plan).unwrap_or_else(|error| {
        // A plan that cannot be serialised is a bug, but losing the operation row because of it
        // would be worse: the row records *that* something was attempted.
        format!("{{\"serialisation_error\":{error:?}}}")
    })
}

fn items_of(plan: &Plan, outcome: &Outcome) -> Vec<OperationItem> {
    plan.changes
        .iter()
        .enumerate()
        .map(|(position, change)| {
            let step = outcome.steps.get(position);
            OperationItem {
                package_id: change.package.clone(),
                version: Some(change.version.clone()),
                // The backend's identifier is what was actually asked for; the store path column
                // has no meaning here, so it stays empty rather than being filled with a guess.
                store_path: None,
                action: change.action.as_str().to_string(),
                status: step.map_or_else(
                    || "failed".to_string(),
                    |step| step.status.item_status(change.action).to_string(),
                ),
                detail: step.map(|step| {
                    format!(
                        "{} via {}; {}; observed {}",
                        change.identifier,
                        change.backend,
                        match &step.reported {
                            crate::execute::Reported::Changed { packages } =>
                                format!("reported changed: {}", packages.join(", ")),
                            crate::execute::Reported::Unchanged => "reported no change".to_string(),
                            crate::execute::Reported::NotRun => "not run (dry run)".to_string(),
                            crate::execute::Reported::Failed { why } => format!("failed: {why}"),
                        },
                        step.observed.as_str()
                    )
                }),
                backend: Some(change.backend.clone()),
                source: Some(change.kind.clone()),
                // What the manager calls it. `package` is what the user typed; a listing can only
                // be matched against this one.
                identifier: Some(change.identifier.clone()),
            }
        })
        .collect()
}

/// Write a completed (or partly completed) execution.
///
/// # Errors
/// State failures. The caller's alternative is not to record, which would leave an operation that
/// happened invisible to `nexa history` and to `nexa doctor`.
pub fn record_outcome(
    store: &StateStore,
    plan: &Plan,
    outcome: &Outcome,
) -> Result<Recorded, StateError> {
    let status = outcome.status();
    let operation = store.begin_operation(
        kind_of(plan),
        scope_of(plan),
        &plan_json(plan),
        plan.dry_run,
    )?;
    store.record_items(operation, &items_of(plan, outcome))?;
    let ledger_status = status.operation_status();
    let note = match status {
        OutcomeStatus::Ambiguous | OutcomeStatus::NotConfirmed => Some(format!(
            "the backend did not confirm the change: {}. Run `nexa verify`",
            outcome.summary()
        )),
        OutcomeStatus::Failed => Some(format!("the change failed: {}", outcome.summary())),
        OutcomeStatus::Confirmed | OutcomeStatus::Planned => None,
    };
    store.finish_operation(operation, ledger_status, note.as_deref())?;
    Ok(Recorded {
        operation,
        status: ledger_status,
    })
}

/// Write an operation that could not even reach the backend.
///
/// This covers a plan that could not be built, a capability that was missing, a privilege that was
/// absent. The user asked for something; the ledger says what it was and why it did not happen.
///
/// # Errors
/// State failures.
pub fn record_failure(store: &StateStore, plan: &Plan, why: &str) -> Result<Recorded, StateError> {
    let operation = store.begin_operation(
        kind_of(plan),
        scope_of(plan),
        &plan_json(plan),
        plan.dry_run,
    )?;
    let items: Vec<OperationItem> = plan
        .changes
        .iter()
        .map(|change| OperationItem {
            package_id: change.package.clone(),
            version: Some(change.version.clone()),
            store_path: None,
            action: change.action.as_str().to_string(),
            status: "failed".to_string(),
            detail: Some(why.to_string()),
            backend: Some(change.backend.clone()),
            source: Some(change.kind.clone()),
            identifier: Some(change.identifier.clone()),
        })
        .collect();
    store.record_items(operation, &items)?;
    store.finish_operation(operation, OperationStatus::Failed, Some(why))?;
    Ok(Recorded {
        operation,
        status: OperationStatus::Failed,
    })
}
