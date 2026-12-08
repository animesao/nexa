//! Transactional application of plans to a profile.
//!
//! The engine sits between three layers it does not own: the resolver decides *what* to
//! install, a backend knows *how* to build and switch profiles, and the state store records
//! *what happened*. The engine's job is the ordering and the guarantees:
//!
//! - every build happens before any profile mutation, so a failed build changes nothing;
//! - the profile is mutated with one backend call per direction;
//! - history is written for successes and failures alike, with the exact plan that ran.
//!
//! ```
//! use nexa_transaction::Options;
//! assert!(Options::dry_run().dry_run);
//! assert_eq!(Options::default().keep_generations, Some(10));
//! ```

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod engine;
pub mod error;
pub mod recipe;
pub mod report;

pub use engine::{Engine, Options};
pub use error::TransactionError;
pub use recipe::RecipeSource;
pub use report::{Execution, ItemOutcome, ItemStatus};
