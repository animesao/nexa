//! Backend abstraction for Nexa.
//!
//! Nexa's core never talks to a package manager directly. It talks to a
//! [`PackageBackend`] implementation, which exposes the operations the transaction
//! engine needs in backend-neutral terms. This keeps Nix replaceable and keeps
//! undocumented Nix details inside a single adapter.
//!
//! ```
//! use nexa_backend::model::StorePath;
//! let path = StorePath::parse("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-firefox-128.0").unwrap();
//! assert_eq!(path.name(), "firefox-128.0");
//! ```

#![deny(missing_docs)]

pub mod behaviour;
pub mod capability;
pub mod error;
pub mod model;
pub mod process;
pub mod select;
pub mod system;

#[doc(hidden)]
pub mod testing;

pub use behaviour::PackageBackend;
pub use capability::{Capabilities, Capability};
pub use error::{BackendError, Result};
pub use model::{
    AppliedChange, AttributeCandidate, AttributeQuery, BackendIdentity, BuildOutput, BuildRequest,
    DerivationSpec, Generation, InstallRequest, InstalledPackage, PackageInfo, ProfileRef,
    ProgressEvent, ProgressSink, RealisationReport, RemoveRequest, RollbackRequest, StorePath,
    StoreVerification,
};
pub use process::{CommandOutcome, ProcessRunner};
pub use select::{
    BackendFacts, Candidate, Evaluation, Preferences, RejectedCandidate, Rejection, Selection,
    Target, evaluate, ordered, select,
};
pub use system::{
    Confirmation, HealthReport, SystemBackend, SystemOutcome, SystemPackage, SystemRequest,
};
