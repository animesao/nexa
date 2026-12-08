//! Deciding *how* a package gets onto this machine, and saying why.
//!
//! ```text
//! manifest variants ──▶ candidates ──┐
//! platform detection ──▶ target ─────┼──▶ select() ──▶ Route
//! backend facts ────────▶ facts ─────┤
//! command-line flags ──▶ preferences ┘
//! ```
//!
//! The router is a thin, honest layer over three things that already exist and are already tested:
//! `nexa-manifest`'s variants, `nexa-platform`'s detection, and `nexa-backend`'s selector. It adds
//! no selection rules of its own. What it adds is:
//!
//! - **One value that answers the whole question.** [`Route`] names the variant, the backend, the
//!   identifier in the backend's vocabulary, the source it came from, the capabilities the
//!   operation needs, the privileges it will take, the warnings a user should see, and every
//!   alternative with the reason it lost.
//! - **Structural failure instead of a fallback.** When nothing fits, [`Router::route`] returns
//!   [`RouteError::NoVariant`] carrying the typed rejections. It never quietly chooses Nix; on a
//!   machine where Nix happens to be installed that would have made every failure look like a
//!   success. Falling back is a separate, explicit procedure that a caller may offer *before* any
//!   transaction starts, with its own confirmation.
//! - **No lying about NixOS.** NixOS keeps its own integration; the router will choose a `nexa` or
//!   `nix` variant there only when the manifest offers one, exactly like anywhere else.
//!
//! # Deliberate absence
//!
//! The router does **not** execute anything. It has no `async fn`, spawns no process and writes no
//! state, so `nexa info` can route a package it is only describing, and a test can exercise every
//! branch without a package manager. Execution is the caller's job, with the backend the route
//! names.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod error;
pub mod route;
pub mod target;
pub mod variants;

pub use error::{RouteError, SelectionFailure};
pub use route::{
    Decision, Operation, Override, RejectionRow, Request, Route, Router, Source, Strictness,
    Warnings, needed_capabilities,
};
pub use target::{
    canonical, claimed_capabilities, facts_of, is_known_backend, known_backends, system_of,
    target_of,
};
pub use variants::{Unrepresentable, candidate_of, candidates, identifier_of};
