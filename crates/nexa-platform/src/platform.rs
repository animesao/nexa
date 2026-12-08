//! The detected platform as one value.

use serde::{Deserialize, Serialize};

use crate::arch::Architecture;
use crate::distro::Distribution;
use crate::init::{InitSystem, SystemdAvailability};
use crate::libc::Libc;

/// Privileges the current process has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Privilege {
    /// Running as uid 0.
    pub is_root: bool,
    /// An elevation tool is available, when known (`sudo`, `doas`).
    pub elevator: Option<Elevator>,
    /// Whether the user is in a group that would let it manage packages without root (some
    /// distributions configure this; Nexa never enables it itself).
    pub unprivileged_package_management: bool,
}

/// An elevation tool found on PATH.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Elevator {
    /// `sudo`.
    Sudo,
    /// `doas`.
    Doas,
}

impl Elevator {
    /// The program name.
    #[must_use]
    pub fn program(self) -> &'static str {
        match self {
            Self::Sudo => "sudo",
            Self::Doas => "doas",
        }
    }
}

impl Privilege {
    /// Not root, no elevator found.
    #[must_use]
    pub fn unprivileged() -> Self {
        Self {
            is_root: false,
            elevator: None,
            unprivileged_package_management: false,
        }
    }
}

/// What kind of environment this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ContainerKind {
    /// No container detected.
    None,
    /// A Docker/Podman container (`.dockerenv`, or a cgroup naming it).
    Container,
    /// A systemd-nspawn machine.
    Nspawn,
    /// A Flatpak sandbox.
    Flatpak,
    /// A Snap sandbox.
    Snap,
    /// Windows Subsystem for Linux.
    Wsl,
    /// A chroot: PID 1 is not the host's init and there is no container marker.
    Chroot,
}

/// Everything detection concluded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformReport {
    /// The machine, distribution, architecture, libc, init and privileges.
    pub platform: crate::detect::Platform,
    /// Problems that did not prevent detection, phrased for a human.
    ///
    /// An empty vector means detection was complete. A non-empty one means the platform still
    /// works but something about it is unusual, and every entry says what.
    pub notices: Vec<String>,
}

/// Convenience: does this platform look like NixOS?
#[must_use]
pub fn is_nixos(distribution: &Distribution) -> bool {
    distribution.declares("nixos")
}

/// Convenience: a one-line description like `Debian GNU/Linux 12 (bookworm) · x86_64 · glibc · systemd`.
#[must_use]
pub fn describe(
    distribution: &Distribution,
    architecture: &Architecture,
    libc: &Libc,
    init: InitSystem,
    systemd: SystemdAvailability,
) -> String {
    let init = if init == InitSystem::None && systemd.any() {
        format!(
            "{init} (systemd: {})",
            if systemd.system { "system" } else { "user" }
        )
    } else {
        init.to_string()
    };
    format!(
        "{} · {} · {} · {init}",
        distribution.summary(),
        architecture.machine,
        libc.family
    )
}
