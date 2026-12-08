//! Distribution package managers, behind [`nexa_backend::SystemBackend`].
//!
//! One adapter frame ([`Engine`]) and one command vocabulary per manager ([`ManagerSpec`]). The
//! frame owns the safety properties; the spec owns only the argv and the parser. That split is why
//! seven managers fit in one crate without seven copies of the same bugs.
//!
//! ```no_run
//! use nexa_backend::SystemBackend as _;
//! use nexa_backend_native::{AptBackend, EngineConfig};
//! use nexa_platform::BackendId;
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let backend = AptBackend::new(EngineConfig::default());
//! let packages = backend.list_installed().await?;
//! println!("{} packages installed", packages.len());
//! # Ok(()) }
//! ```
//!
//! Nothing here runs while the crate is merely linked: a backend is constructed explicitly, and
//! `detect` is what decides whether its manager exists.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

mod adapters;
mod engine;
mod journal;
mod output;

pub mod manager;

pub use adapters::{
    ApkBackend, AptBackend, DnfBackend, ManagerBackend, NativeBackendConfig, PacmanBackend,
    PortageBackend, XbpsBackend, ZypperBackend, backend_for,
};
pub use engine::{Engine, EngineConfig, Root, is_lock_contention};
pub use journal::{Entry, Journal};
pub use manager::{ALL, Command, Listing, ManagerSpec, spec_for};
pub use output::{
    parse_apk, parse_apk_search, parse_apt_search, parse_deb822, parse_listing, parse_pacman,
    parse_xbps,
};
