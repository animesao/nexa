//! NixOS integration: read the system, plan, and refuse anything that is not a review.
//!
//! Nexa does not own the system. NixOS does, through `configuration.nix` and
//! `nixos-rebuild`. This crate therefore never edits a configuration file, never touches the
//! bootloader, and never runs a reconfiguration without the user having read a plan. Its job is to
//! make the safe path the easy one:
//!
//! * [`Declaration`] is the single description of what a machine should contain, written by the
//!   NixOS module and read by the CLI, so both see the same data.
//! * [`SystemState`] reads the *real* NixOS generations, so rollback is NixOS's rollback.
//! * [`Plan`] is computed from data before anything happens, and `nexa system rebuild` refuses to
//!   act without one.
//!
//! # What is deliberately absent
//!
//! There is no code here that writes `configuration.nix`, selects a boot entry, repartitions
//! anything, or runs `nixos-rebuild switch` implicitly. Those are the operations that break
//! machines, and a package manager is not the right place to have them behind a convenience flag.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod declaration;
pub mod error;
pub mod generations;
pub mod plan;

pub use declaration::{Declaration, DECLARATION_FORMAT, default_path};
pub use error::SystemError;
pub use generations::{SYSTEM_PROFILE_DIR, SystemGeneration, SystemState};
pub use plan::{Plan, Step};
