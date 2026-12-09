//! Where software comes from, in one vocabulary.
//!
//! Nexa already had two contracts: [`nexa_backend::PackageBackend`] builds artifacts, and
//! [`nexa_backend::SystemBackend`] drives a distribution's manager. Neither can say "search a
//! remote catalogue and tell me what fits this machine", which is what Nixpkgs, the AUR, a Nexa
//! catalogue and GitHub Releases each need to say in their own terms. This crate is that third
//! contract, and it adds no new package manager.
//!
//! ```text
//!            ┌─────────────┐
//!  query ───▶│  Adapter    │──▶ candidates (with trust, artifact, warnings)
//!            └─────────────┘
//!                   ▲
//!       ┌───────────┼───────────┬──────────┐
//!   Nixpkgs      AUR / GitHub   Nexa      apt, pacman, ...
//! ```
//!
//! Three rules hold for every adapter:
//!
//! 1. **A capability that is not claimed is refused, not attempted.** [`Adapter::search`] and its
//!    siblings return [`SourceError::Unsupported`] by default; a source overrides only what it
//!    really does, and a caller asks [`Adapter::supports`] first.
//! 2. **Identity travels with the name.** [`PackageIdentifier`] is `nixpkgs:firefox` versus
//!    `pacman:firefox` versus `aur:firefox`, so "the same package name" is never mistaken for "the
//!    same package".
//! 3. **Trust is a level, and it changes what happens.** [`TrustLevel`] is compared, not printed:
//!    an unsigned or untrusted candidate cannot be installed without an explicit flag.
//!
//! # The unified candidate, and why it is a second type
//!
//! [`Candidate`] is a source's answer: nine fields every adapter can fill honestly. A resolver needs
//! more - what kind of thing the package is, what it needs in order to run, and which fields nobody
//! supplied - without any of that becoming a source's opinion about policy. [`UnifiedCandidate`]
//! wraps a `Candidate` and adds exactly that, and every field it adds is optional with `None`
//! meaning **unknown**:
//!
//! ```text
//! Candidate ──conversion──▶ UnifiedCandidate ──validation──▶ UnifiedCandidate
//!   (source says)             (typed, with unknowns)          (coherent, or refused)
//! ```
//!
//! Three rules apply to it, and each is enforced rather than documented:
//!
//! 1. **Provenance is copied, never inferred.** [`UnifiedCandidate::from_source`] is total and
//!    never guesses; [`validation::validate_identity`] refuses a candidate whose identifier or
//!    package type its source could not have produced.
//! 2. **Unknown is not compatible.** [`Verdict`] has four values and only
//!    [`Verdict::permits_install`] permits installation; a candidate nothing is known about is
//!    `Unknown`, which is a refusal.
//! 3. **Nothing is dropped silently.** [`rank`] returns every refusal as a typed [`Rejection`].
//!
//! # What this crate does not do
//!
//! It does not fetch or write anything, it does not install, and it runs a program only through
//! [`Runner`], which a test can substitute. Concrete adapters (`nexa-source-nix`,
//! `nexa-source-github`, ...) are separate crates that depend on this one, so the identity, the
//! registry, the candidate model and the ranking stay testable without a network or a package
//! manager.
//!
//! Ranking is **proposed**, not settled: the weights in [`Score`] implement RFC-012's staged plan
//! (Stage B) and are documented so they can be reviewed before anything installs on the strength of
//! them. Nothing in this crate can install, so an unagreed policy here can only change an order,
//! never a machine.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod adapter;
pub mod candidate;
pub mod capability;
pub mod compatibility;
pub mod download;
pub mod identity;
pub mod model;
pub mod registry;
pub mod resolve;
pub mod runner;
pub mod validation;

pub use adapter::{Adapter, SearchPage, SearchQuery, SourceError, effective_trust, unsupported};
pub use candidate::{
    MetadataOrigin, PackageMetadata, PackageType, Provenance, Signature, SignatureKind,
    UnifiedCandidate,
};
pub use capability::{SourceCapabilities, SourceCapability};
pub use compatibility::{
    Check, Compatibility, CompatibilityField, MachineContext, Verdict,
};
pub use download::{Downloaded, digest_eq, digest_of, verify_bytes};
pub use identity::{IdentifierError, PackageIdentifier, SourceKind};
pub use model::{Artifact, ArtifactFormat, Candidate, SourceDescriptor, Transport, TrustLevel};
pub use registry::{Entry, Registry, installs_artifacts};
pub use resolve::{
    Policy, Ranked, Rejected, Rejection, Resolution, Score, SourceFailure, conflict_groups, rank,
    same_package,
};
pub use runner::{Invocation, LiveRunner, Runner, RunnerError};
pub use validation::{
    Findings, Problem, ProblemKind, validate, validate_identity, validate_shape, validate_trust,
};
