//! Linux platform detection.
//!
//! Everything here answers "what machine am I on?" without assuming an answer. The two rules
//! this crate exists to enforce:
//!
//! 1. **Observed facts beat declared ones.** `/etc/os-release` is read as a *declaration*, and
//!    `ID_LIKE` is only a fallback. Whether `apt-get` exists is checked by looking for it, not by
//!    trusting that Ubuntu's `ID_LIKE=debian` means apt is installed.
//! 2. **Unknown is a value, not an error.** A distribution with no `/etc/os-release`, a container
//!    with no init, a chroot with no package manager: each produces a platform with that field
//!    empty and the reason recorded, so the caller decides what it means.
//!
//! Nothing here writes anything, requires root, or assumes systemd. The only files read are
//! `/etc/os-release`, `/etc/lsb-release`, `/proc/self/maps`, `/proc/1/comm` and `/etc/init.d`.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

mod arch;
mod command;
mod detect;
mod discover;
mod distro;
mod init;
mod libc;
mod os_release;
mod platform;
mod privilege;

pub use arch::{Architecture, CpuArch, Userland};
pub use command::Probe;
// `Sys` is the argument `Detector::new` takes, so a caller injecting a test surface has to be able
// to name it. It was `pub` in a public module that was not re-exported.
pub use detect::{Detector, Platform, Sys};
pub use discover::{BackendId, Manager, Tool};
pub use distro::{Distribution, DistroFamily};
pub use init::{InitSystem, SystemdAvailability};
pub use libc::{Libc, LibcFamily};
pub use os_release::OsRelease;
pub use platform::{ContainerKind, Elevator, PlatformReport, Privilege};

/// Result alias used throughout this crate.
pub type Result<T, E = PlatformError> = std::result::Result<T, E>;

/// Why detection produced an empty or partial answer.
#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    /// A file that detection needed could not be read.
    #[error("cannot read {path}: {reason}")]
    Unreadable {
        /// Path that was tried.
        path: String,
        /// Why it failed.
        reason: String,
    },
    /// A probe ran but its output was unusable.
    #[error("cannot determine {field}: {reason}")]
    Undetermined {
        /// Field that could not be determined.
        field: &'static str,
        /// Human explanation, including what was tried.
        reason: String,
    },
    /// An I/O error while probing.
    #[error("i/o error while probing {what}: {source}")]
    Io {
        /// What was being probed.
        what: &'static str,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
}
