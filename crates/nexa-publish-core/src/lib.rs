//! The publishing pipeline, without argument parsing.
//!
//! `nexa-build` and `nexa-publish` are thin shells over this crate; the tests use it directly.
//! The pipeline is:
//!
//! ```text
//! manifest ─► validate ─► write content ─► upsert channel index
//!          ─► sign the TUF chain ─► swap it in ─► prove a client verifies it
//! ```
//!
//! Promotion (`promote`) rewrites indexes and signatures only: the artefact is never rebuilt.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod build;
pub mod descriptor;
pub mod error;
pub mod pipeline;
pub mod record;
pub mod repo;
pub mod staging;
pub mod validate;

pub use build::{BUILD_RECORD_FILE, BuildRecord};
pub use error::PublishError;
pub use repo::PathSegment;
pub use pipeline::{PublicationOutcome, PublishRequest, describe, promote, publish, resign};
pub use record::{Publication, PublishedOutput};
pub use repo::Repository;
pub use validate::{TARGET_SYSTEMS, Validated, validate};
