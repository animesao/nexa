//! Profile locations, generation bookkeeping and backend reconciliation.
//!
//! ```
//! use nexa_profiles::ProfileLayout;
//! let layout = ProfileLayout::new("/home/tester", "/home/tester/.local/state/nexa");
//! assert!(layout.user_profile("default").starts_with("/home/tester/.local/state/nexa"));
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
