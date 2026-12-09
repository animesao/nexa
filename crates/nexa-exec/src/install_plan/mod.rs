//! Install plans: a typed, serialisable, digest-verified snapshot of one resolution result.
//!
//! This module implements Stage C of the unified install transaction (RFC-012). It builds a plan
//! from a `nexa-source` resolver result, digests it over canonical bytes, and validates the
//! integrity of a serialised plan. It is deliberately **read-only**: it does not install, download,
//! extract, or execute anything, and it never claims a plan is safe to execute.
//!
//! # Module layout
//!
//! - [`build`] — [`InstallPlanBuilder`], the only public way to build a plan, which re-checks
//!   every invariant at the boundary.
//! - [`canonical`] — the hand-written canonical JSON encoder (fixed field order, `None` vs absent,
//!   empty vs absent, deterministic collection ordering, no floats).
//! - [`digest`] — [`PlanDigest`], a SHA-256 digest over canonical bytes with domain separation
//!   from artifact digests, checksums, signatures and consent.
//! - [`integrity`] — typed integrity validation ([`PlanError`], [`UnverifiedPlan`],
//!   [`SerialisedPlan`], [`IntegrityResult`]).
//! - [`model`] — the [`InstallPlanV1`] data model and its canonical encoding ([`to_canonical`]).
//! - [`tests`] — Stage C test groups A–G (`cfg(test)` only).
//!
//! # What this module is not
//!
//! It is not an installer, a transaction, a consent mechanism, or a rollback. Those belong to
//! later stages (D, E, F). A plan that passes integrity is **not** executable and **not** ready:
//! integrity means "the bytes match the stored digest", nothing more.

pub mod build;
pub mod canonical;
pub mod digest;
pub mod integrity;
pub mod model;

#[cfg(test)]
mod tests;

pub use build::{InstallPlanBuilder, PlanInput};
pub use digest::PlanDigest;
pub use integrity::{
    IntegrityResult, PlanError, SerialisedPlan, UnverifiedPlan,
};
pub use model::{
    DigestAlgorithm, InstallPlanV1, PlanAction, PlanArtifact, PlanCompatibility, PlanIntent,
    PlanTrustBasis, PlanVersion,
};
