//! Running the plan, one backend at a time, and never claiming more than was confirmed.

use nexa_backend::{
    BackendError, Confirmation, ProgressSink, SystemBackend, SystemOutcome, SystemRequest,
};
use serde::Serialize;

use crate::confirm::{Confirm, PackagePresence, SystemLister, check, concluded};
use crate::plan::{Plan, PlanAction, PlanError};

/// What one step came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepResult {
    /// Nexa package id.
    pub package: String,
    /// Backend's identifier.
    pub identifier: String,
    /// Backend.
    pub backend: String,
    /// What was attempted.
    pub action: PlanAction,
    /// What the backend said it did.
    pub reported: Reported,
    /// What the backend then showed.
    pub observed: PackagePresence,
    /// The conclusion.
    pub status: OutcomeStatus,
    /// Anything the backend printed that a human should read.
    pub messages: Vec<String>,
}

/// The backend's own claim about what happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "reported", rename_all = "kebab-case")]
pub enum Reported {
    /// It ran and reported the packages it changed.
    Changed {
        /// Names it named.
        packages: Vec<String>,
    },
    /// It ran, and said nothing changed.
    Unchanged,
    /// It did not run, by design: a dry run.
    NotRun,
    /// It refused or failed.
    Failed {
        /// Why.
        why: String,
    },
}

/// The conclusion, and it is deliberately not a boolean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutcomeStatus {
    /// The backend confirmed it.
    Confirmed,
    /// The backend ran, and what it lists does not show the change.
    NotConfirmed,
    /// The backend ran, and could not be asked afterwards.
    Ambiguous,
    /// The backend refused or failed; nothing was changed as far as Nexa knows.
    Failed,
    /// A dry run: nothing was asked and nothing changed.
    Planned,
}

impl OutcomeStatus {
    /// Whether this counts as success for the ledger. Only a confirmation does.
    #[must_use]
    pub fn is_success(self) -> bool {
        matches!(self, Self::Confirmed)
    }

    /// The `operation_items.status` value.
    #[must_use]
    pub fn item_status(self, action: PlanAction) -> &'static str {
        match (self, action) {
            (Self::Confirmed, PlanAction::Install) => "installed",
            (Self::Confirmed, PlanAction::Upgrade) => "upgraded",
            (Self::Confirmed, PlanAction::Remove) => "removed",
            (Self::Planned, _) => "planned",
            (Self::Failed, _) => "failed",
            // `ambiguous` exists as its own value: see migration 0006.
            (Self::Ambiguous, _) | (Self::NotConfirmed, _) => "ambiguous",
        }
    }

    /// The `operations.status` value for a whole operation made of such steps.
    #[must_use]
    pub fn operation_status(self) -> nexa_state::OperationStatus {
        use nexa_state::OperationStatus as S;
        match self {
            Self::Confirmed => S::Succeeded,
            Self::Planned => S::Succeeded,
            Self::Failed => S::Failed,
            Self::Ambiguous | Self::NotConfirmed => S::Ambiguous,
        }
    }
}

/// Everything that happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Outcome {
    /// One per planned step, in plan order.
    pub steps: Vec<StepResult>,
    /// Whether every step was confirmed.
    pub all_confirmed: bool,
    /// Whether any step reached an ambiguous or unconfirmed state.
    pub any_ambiguous: bool,
}

impl Outcome {
    /// The operation-level conclusion: success only when every step was confirmed.
    #[must_use]
    pub fn status(&self) -> OutcomeStatus {
        if self.steps.is_empty() {
            return OutcomeStatus::Planned;
        }
        if self
            .steps
            .iter()
            .any(|step| step.status == OutcomeStatus::Failed)
        {
            return OutcomeStatus::Failed;
        }
        if self.steps.iter().any(|step| {
            matches!(
                step.status,
                OutcomeStatus::Ambiguous | OutcomeStatus::NotConfirmed
            )
        }) {
            return OutcomeStatus::Ambiguous;
        }
        if self
            .steps
            .iter()
            .any(|step| step.status == OutcomeStatus::Planned)
        {
            return OutcomeStatus::Planned;
        }
        OutcomeStatus::Confirmed
    }

    /// A one-line summary, honest about what was and was not confirmed.
    #[must_use]
    pub fn summary(&self) -> String {
        let confirmed = self
            .steps
            .iter()
            .filter(|step| step.status == OutcomeStatus::Confirmed)
            .count();
        let ambiguous = self
            .steps
            .iter()
            .filter(|step| {
                matches!(
                    step.status,
                    OutcomeStatus::Ambiguous | OutcomeStatus::NotConfirmed
                )
            })
            .count();
        let failed = self
            .steps
            .iter()
            .filter(|step| step.status == OutcomeStatus::Failed)
            .count();
        let planned = self
            .steps
            .iter()
            .filter(|step| step.status == OutcomeStatus::Planned)
            .count();
        let mut parts = Vec::new();
        if confirmed > 0 {
            parts.push(format!("{confirmed} confirmed"));
        }
        if ambiguous > 0 {
            parts.push(format!(
                "{ambiguous} not confirmed by the backend (see `nexa verify`)"
            ));
        }
        if failed > 0 {
            parts.push(format!("{failed} failed"));
        }
        if planned > 0 {
            parts.push(format!("{planned} planned"));
        }
        if parts.is_empty() {
            "nothing to do".to_string()
        } else {
            parts.join(", ")
        }
    }
}

/// Execute a plan against one backend.
///
/// The backend is handed in, so this function is the same for a real manager and for a scripted
/// one in a test. `dry_run` must match the plan's own flag; a dry run asks the backend for a plan
/// (which the adapters answer without spawning anything, or refuse when their manager has no
/// simulation mode) and confirms nothing.
///
/// # Errors
/// [`PlanError`] when the plan cannot be executed as written (more than one backend, a kind this
/// path does not perform). A backend refusal is *not* an error here: it is a
/// [`OutcomeStatus::Failed`] step, because a failure of step 2 of 3 must not lose step 1's result.
pub async fn execute(
    plan: &Plan,
    backend: &dyn SystemBackend,
    lister: &dyn SystemLister,
    sink: &dyn ProgressSink,
) -> Result<Outcome, PlanError> {
    let only = plan
        .single_backend()
        .map_err(|detail| PlanError::MissingCapability {
            backend: plan.backends.join(", "),
            operation: "one transaction".to_string(),
            detail,
        })?;
    if only != backend.name() {
        return Err(PlanError::MissingCapability {
            backend: only.to_string(),
            operation: "this backend".to_string(),
            detail: format!(
                "the plan names `{only}` and the backend handed in calls itself `{}`",
                backend.name()
            ),
        });
    }

    let mut steps = Vec::new();
    for change in &plan.changes {
        let confirm = confirm_for(change);
        if plan.dry_run {
            steps.push(StepResult {
                package: change.package.clone(),
                identifier: change.identifier.clone(),
                backend: change.backend.clone(),
                action: change.action,
                reported: Reported::NotRun,
                observed: check(lister, &confirm).await,
                status: OutcomeStatus::Planned,
                messages: Vec::new(),
            });
            continue;
        }

        let request = SystemRequest::new(vec![change.identifier.clone()], Confirmation::Confirmed);
        let result: Result<SystemOutcome, BackendError> = match change.action {
            PlanAction::Install => backend.install(&request, sink).await,
            PlanAction::Remove => backend.remove(&request, sink).await,
            PlanAction::Upgrade => backend.upgrade(&request, sink).await,
        };

        let (reported, messages, failure) = match result {
            Ok(outcome) => {
                let reported = if outcome.applied {
                    let mut named = outcome.installed.clone();
                    named.extend(outcome.removed.iter().cloned());
                    if named.is_empty() {
                        Reported::Changed {
                            packages: vec![change.identifier.clone()],
                        }
                    } else {
                        Reported::Changed { packages: named }
                    }
                } else {
                    Reported::Unchanged
                };
                (reported, outcome.messages, None)
            }
            Err(error) => (
                Reported::Failed {
                    why: error.to_string(),
                },
                Vec::new(),
                Some(error),
            ),
        };

        // The confirmation is a fresh question to the backend, asked after the change. It is
        // asked even when the backend failed, because a manager can fail *after* doing the work.
        let observed = check(lister, &confirm).await;
        let status = match (failure.is_some(), concluded(&confirm, &observed)) {
            // No confirmation was possible: the answer is not "failed", it is "unknown".
            (_, None) => OutcomeStatus::Ambiguous,
            (true, Some(true)) => {
                // The manager reported a failure but the machine shows the change. That is not a
                // success — Nexa's job is not to overrule the manager — but it is not a plain
                // failure either, so it stays ambiguous and the detail carries the error.
                OutcomeStatus::Ambiguous
            }
            (true, Some(false)) => OutcomeStatus::Failed,
            (false, Some(true)) => OutcomeStatus::Confirmed,
            (false, Some(false)) => OutcomeStatus::NotConfirmed,
        };

        steps.push(StepResult {
            package: change.package.clone(),
            identifier: change.identifier.clone(),
            backend: change.backend.clone(),
            action: change.action,
            reported,
            observed,
            status,
            messages,
        });
    }

    let all_confirmed = !steps.is_empty()
        && steps
            .iter()
            .all(|step| step.status == OutcomeStatus::Confirmed);
    let any_ambiguous = steps.iter().any(|step| {
        matches!(
            step.status,
            OutcomeStatus::Ambiguous | OutcomeStatus::NotConfirmed
        )
    });
    Ok(Outcome {
        steps,
        all_confirmed,
        any_ambiguous,
    })
}

fn confirm_for(change: &crate::plan::PlannedChange) -> Confirm {
    match change.action {
        PlanAction::Install | PlanAction::Upgrade => Confirm::Present {
            backend: change.backend.clone(),
            identifier: change.identifier.clone(),
        },
        PlanAction::Remove => Confirm::Absent {
            backend: change.backend.clone(),
            identifier: change.identifier.clone(),
        },
    }
}
