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
//! # What this crate does not do
//!
//! It does not fetch or write anything, and it runs a program only through [`Runner`], which a test
//! can substitute. Concrete adapters (`nexa-source-nix`, `nexa-source-github`, ...) are separate
//! crates that depend on this one, so the identity, the registry and the capability rules stay
//! testable without a network or a package manager.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod adapter;
pub mod capability;
pub mod download;
pub mod identity;
pub mod model;
pub mod registry;
pub mod runner;

pub use adapter::{Adapter, SearchPage, SearchQuery, SourceError, effective_trust, unsupported};
pub use capability::{SourceCapabilities, SourceCapability};
pub use download::{Downloaded, digest_eq, digest_of, verify_bytes};
pub use identity::{IdentifierError, PackageIdentifier, SourceKind};
pub use model::{Artifact, ArtifactFormat, Candidate, SourceDescriptor, Transport, TrustLevel};
pub use registry::{Entry, Registry, installs_artifacts};
pub use runner::{Invocation, LiveRunner, Runner, RunnerError};
