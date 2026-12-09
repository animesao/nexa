//! Doing what the router decided, and recording only what the backend confirmed.
//!
//! ```text
//! Route ──▶ Plan (printed, and refusable) ──▶ Backend ──▶ Confirmation ──▶ Ledger
//! ```
//!
//! The three rules this crate exists to enforce:
//!
//! 1. **Nothing is recorded as success before the backend confirms it.** A distribution manager
//!    exits zero and prints prose; that is not a confirmation. After a change Nexa re-asks the
//!    backend what it has and looks for the package. Found → `installed`. Gone → `removed`.
//!    Neither → [`OutcomeStatus::Ambiguous`], which is recorded as `ambiguous` and never as success.
//! 2. **A plan is shown before it is executed, and it is a real object.** [`Plan`] is printible,
//!    serialisable and carries every "why": which backend, which identifier, which capabilities,
//!    whether it needs root, and what would have to be true for it to work.
//! 3. **Resolution is not execution.** Everything here takes a backend that was handed in, so the
//!    same code runs against a fake in tests and against the real manager in CI.
//!
//! The Nix path is deliberately *not* here: `nexa-transaction` already owns it end to end, with
//! store paths and generations, and routing a Nix-variant package into that path is the caller's
//! job (see `nexa-cli`). This crate is for the backends that speak package names.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod confirm;
pub mod execute;
pub mod install_plan;
pub mod plan;
pub mod record;

pub use confirm::{
    Confirm, ConfirmError, PackagePresence, Scripted, Sequence, SystemLister, check, concluded,
    matches_identifier, presence, presence_or_unknown, sequence_last,
};
pub use execute::{Outcome, OutcomeStatus, Reported, StepResult, execute};
pub use plan::{Plan, PlanAction, PlanError, PlannedChange, plan_for};
pub use record::{Recorded, kind_of, record_failure, record_outcome, scope_of};

pub use install_plan::{
    InstallPlanBuilder, InstallPlanV1, IntegrityResult, PlanDigest, PlanInput, SerialisedPlan,
    UnverifiedPlan,
};
