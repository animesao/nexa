//! Profile locations, generation bookkeeping and backend reconciliation.
//!
//! ```
//! use nexa_profiles::ProfileLayout;
//! let layout = ProfileLayout::new("/home/tester", "/home/tester/.local/state/nexa");
//! // `user_profile` validates the name, so it returns a `Result` rather than a path.
//! let profile = layout.user_profile("default").expect("a valid profile name");
//! assert!(profile.starts_with("/home/tester/.local/state/nexa"));
//! ```

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod drift;
pub mod error;
pub mod layout;
pub mod manager;

pub use drift::{Drift, DriftReport};
pub use error::ProfileError;
pub use layout::{ProfileLayout, SYSTEM_PROFILE};
pub use manager::{ProfileManager, ProfileStatus};
