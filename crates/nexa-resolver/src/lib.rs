//! Dependency resolution and install planning.
//!
//! ```
//! # use nexa_resolver::{Plan, Step, InstallReason};
//! let plan = Plan::new(nexa_manifest::Channel::Stable, "x86_64-linux");
//! assert!(plan.is_empty());
//! ```

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod error;
pub mod graph;
pub mod plan;
pub mod resolve;

pub use error::ResolverError;
pub use graph::{ResolutionGraph, ResolvedNode};
pub use plan::{InstallReason, Plan, Step, SystemChange};
pub use resolve::{InstalledState, Request, Resolver, split_store_name};
