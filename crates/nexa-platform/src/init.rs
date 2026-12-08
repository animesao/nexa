//! Init system detection.
//!
//! Nexa does not require an init system. This exists so `nexa doctor` and `nexa platform` can say
//! what is there, and so code that might want a service (never the core) can check rather than
//! assume. Detection is by observable fact: PID 1's name, then the presence of the well-known
//! runtime paths.

use serde::{Deserialize, Serialize};

/// The init system, as observed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InitSystem {
    /// systemd is PID 1.
    Systemd,
    /// OpenRC (Alpine, Gentoo/Artix, Devuan).
    OpenRc,
    /// runit (Void Linux).
    Runit,
    /// s6.
    S6,
    /// dinit.
    Dinit,
    /// SysV init.
    SysV,
    /// Upstart.
    Upstart,
    /// BusyBox init or another simple `init`.
    Other,
    /// Nothing is PID 1 in a way Nexa recognises: a container, a chroot, `tini`, or no `/proc`.
    None,
}

impl InitSystem {
    /// Machine name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Systemd => "systemd",
            Self::OpenRc => "openrc",
            Self::Runit => "runit",
            Self::S6 => "s6",
            Self::Dinit => "dinit",
            Self::SysV => "sysv",
            Self::Upstart => "upstart",
            Self::Other => "other",
            Self::None => "none",
        }
    }

    /// Classify PID 1's command name.
    #[must_use]
    pub fn from_pid1(comm: &str) -> Self {
        let comm = comm.trim();
        match comm {
            "systemd" => Self::Systemd,
            "openrc-init" | "openrc" => Self::OpenRc,
            "runit" | "runit-init" => Self::Runit,
            "s6-svscan" | "s6-linux-init" => Self::S6,
            "dinit" => Self::Dinit,
            "init" => Self::SysV,
            "upstart" => Self::Upstart,
            "" => Self::None,
            _ => Self::Other,
        }
    }

    /// Whether systemd is available in either the system or the user session.
    ///
    /// Reported as a pair because they are genuinely different: a container usually has a user
    /// session bus without a system manager, and a WSL distribution can have the reverse.
    #[must_use]
    pub fn detect_systemd(this: InitSystem) -> SystemdAvailability {
        SystemdAvailability {
            system: this == Self::Systemd,
            user: std::env::var_os("XDG_RUNTIME_DIR")
                .map(|dir| std::path::Path::new(&dir).join("systemd/private").exists())
                .unwrap_or(false)
                || std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|value| {
                    value.to_string_lossy().contains("systemd")
                }),
        }
    }
}

impl std::fmt::Display for InitSystem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether systemd is usable, per scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemdAvailability {
    /// A system manager is running.
    pub system: bool,
    /// A user manager is running.
    pub user: bool,
}

impl SystemdAvailability {
    /// Neither scope.
    #[must_use]
    pub fn none() -> Self {
        Self {
            system: false,
            user: false,
        }
    }

    /// Whether any scope is available.
    #[must_use]
    pub fn any(&self) -> bool {
        self.system || self.user
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn recognises_the_common_init_systems() {
        assert_eq!(InitSystem::from_pid1("systemd\n"), InitSystem::Systemd);
        assert_eq!(InitSystem::from_pid1("openrc-init"), InitSystem::OpenRc);
        assert_eq!(InitSystem::from_pid1("runit"), InitSystem::Runit);
        assert_eq!(InitSystem::from_pid1("dinit"), InitSystem::Dinit);
        assert_eq!(InitSystem::from_pid1("init"), InitSystem::SysV);
    }

    #[test]
    fn a_container_init_is_named_not_guessed() {
        // `tini`, `dumb-init` and Nexa's own test harness all land here.
        assert_eq!(InitSystem::from_pid1("tini"), InitSystem::Other);
        assert_eq!(InitSystem::from_pid1(""), InitSystem::None);
    }

    #[test]
    fn systemd_availability_reports_both_scopes() {
        let availability = InitSystem::detect_systemd(InitSystem::Systemd);
        assert!(availability.system);
        assert!(availability.any());
        let none = InitSystem::detect_systemd(InitSystem::None);
        assert!(!none.system);
    }
}
