//! Verified repository synchronisation.
//!
//! `nexa sync` is the only command that talks to a repository over the network. It exists so that
//! every other command does not have to: `search`, `info` and `install` read a local copy that a
//! sync produced, which makes them fast, offline-capable, and — more importantly — means the
//! metadata they use was verified once, in one place, with one implementation.
//!
//! # The order that matters
//!
//! ```text
//! descriptor ──▶ first root? ──▶ root ──▶ timestamp ──▶ snapshot ──▶ targets
//!                                                  │
//!                     index + manifests ◀─────────┘ (each checked against targets)
//!                                                  │
//!                              staging ──▶ current  (two renames)
//! ```
//!
//! Nothing is written to the live copy until every check has passed, and each file that *is*
//! written is written from the bytes that were verified.
//!
//! # What this crate does not do
//!
//! It does not decide policy (`nexa-security`), sign anything (`nexa-signing`), or own the state
//! database's schema (`nexa-state`). It reads the trust record, performs the update, and writes
//! the new record back.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod error;
pub mod fetcher;
pub mod pipeline;
pub mod store;
pub mod trust;

pub use error::SyncError;
pub use pipeline::{SyncOutcome, SyncRequest, fetcher_for, offline, sync, sync_all};
pub use store::{Recovery, Store, SyncRecord, VerifiedCopy};
pub use trust::TrustState;
