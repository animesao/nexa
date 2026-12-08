//! Privilege detection without `/proc` parsing and without spawning anything privileged.

use crate::command;
use crate::platform::{Elevator, Privilege};

/// Whether this process is root, according to `id -u`.
///
/// `id` is one of the few programs that is always present, and it answers the question the kernel
/// would answer. When it is missing (a broken environment), the answer is "not root": Nexa must
/// never *assume* elevation.
#[must_use]
pub fn is_root() -> bool {
    if let Some(probe) = command::run(std::path::Path::new("/usr/bin/id"), &["-u"]) {
        if probe.ok() {
            return probe.stdout.trim() == "0";
        }
    }
    if let Some(probe) = command::run(std::path::Path::new("id"), &["-u"]) {
        if probe.ok() {
            return probe.stdout.trim() == "0";
        }
    }
    false
}

/// Find an elevation tool. Finding one does not mean using it: Nexa never escalates on its own.
#[must_use]
pub fn elevator() -> Option<Elevator> {
    // Order matters and is the documented preference: sudo first, then doas.
    [Elevator::Sudo, Elevator::Doas]
        .into_iter()
        .find(|elevator| command::lookup(elevator.program()).is_some())
}

/// Whether the user can manage packages without elevation.
///
/// True only when the current process can write to the directories a manager needs, which is the
/// observable version of "you are in the right group". Nothing here changes a group.
#[must_use]
pub fn unprivileged_package_management() -> bool {
    // A few distributions let members of a dedicated group run the manager: `wheel` on Alpine,
    // `_apt`-adjacent setups elsewhere, and Nix's single-user install. The check is a writability
    // probe on the database the manager owns, or on the Nix store.
    let candidates = [
        "/var/lib/dpkg",
        "/var/cache/apt",
        "/var/lib/pacman",
        "/lib/apk/db",
        "/var/lib/xbps",
    ];
    candidates.iter().any(|path| {
        let path = std::path::Path::new(path);
        path.exists() && is_writable(path)
    })
}

fn is_writable(path: &std::path::Path) -> bool {
    // `access(2)` without libc bindings: try to open a directory handle for writing is not
    // possible, so use metadata of a probe attempt through `OpenOptions` on the directory itself.
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .is_ok()
}

/// Assemble [`Privilege`] from the three probes.
#[must_use]
pub fn detect() -> Privilege {
    let is_root = is_root();
    Privilege {
        is_root,
        elevator: if is_root { None } else { elevator() },
        unprivileged_package_management: !is_root && unprivileged_package_management(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn root_detection_agrees_with_the_process_uid() {
        // The test process is not root in CI, and this asserts the probe is reading the same
        // answer the kernel would give rather than a constant.
        let detected = is_root();
        let expected = std::fs::read_to_string("/proc/self/status").map_or(false, |status| {
            status
                .lines()
                .find(|line| line.starts_with("Uid:"))
                .is_some_and(|line| line.split_whitespace().nth(1) == Some("0"))
        });
        assert_eq!(detected, expected);
    }

    #[test]
    fn an_unprivileged_platform_reports_no_elevation_by_default() {
        let privilege = Privilege::unprivileged();
        assert!(!privilege.is_root);
        assert!(privilege.elevator.is_none());
    }
}
