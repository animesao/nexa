//! Assembling the platform, with every input injectable so the whole thing is testable.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::arch::Architecture;
use crate::command;
use crate::discover::{self, Manager};
use crate::distro::Distribution;
use crate::init::{InitSystem, SystemdAvailability};
use crate::libc::Libc;
use crate::os_release::OsRelease;
use crate::platform::{ContainerKind, Elevator, PlatformReport, Privilege};
use crate::privilege;

/// Everything detection concluded about the machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Platform {
    /// Distribution as declared by `/etc/os-release`.
    pub distribution: Distribution,
    /// Architecture, libc and userspace.
    pub architecture: Architecture,
    /// libc details.
    pub libc: Libc,
    /// Init system, as observed.
    pub init: InitSystem,
    /// systemd availability per scope.
    pub systemd: SystemdAvailability,
    /// Privileges of the current process.
    pub privilege: Privilege,
    /// The environment this looks like.
    pub container: ContainerKind,
    /// Every backend Nexa knows, with what was found for it.
    pub managers: Vec<Manager>,
    /// Whether `/etc/os-release` could be read.
    pub has_os_release: bool,
}

impl Platform {
    /// Managers that are actually usable.
    pub fn available_managers(&self) -> impl Iterator<Item = &Manager> {
        self.managers.iter().filter(|manager| manager.available())
    }

    /// Managers that can change what the operating system has installed.
    ///
    /// AppImage is excluded: Nexa is that "manager" itself and needs no tool, so it is available on
    /// every machine and would otherwise make "this system has a package manager" always true.
    pub fn available_system_managers(&self) -> impl Iterator<Item = &Manager> {
        self.available_managers()
            .filter(|manager| manager.backend.is_system_manager())
    }

    /// Whether Nix itself is installed (independent of NixOS).
    #[must_use]
    pub fn has_nix(&self) -> bool {
        self.managers
            .iter()
            .any(|manager| manager.backend == discover::BackendId::Nix && manager.available())
    }

    /// Whether this machine runs NixOS.
    ///
    /// A NixOS machine is one where the distribution declares `nixos`. Installing Nix on Debian
    /// does not make it NixOS, and this function is the only place that distinction is drawn.
    #[must_use]
    pub fn is_nixos(&self) -> bool {
        self.distribution.declares("nixos")
    }

    /// The system string the resolver uses, e.g. `x86_64-linux`.
    #[must_use]
    pub fn system(&self) -> String {
        self.architecture.system()
    }

    /// Everything unusual about this machine, in the order a user should read it.
    #[must_use]
    pub fn notices(&self) -> Vec<String> {
        let mut notices = Vec::new();
        if !self.has_os_release {
            notices.push(
                "/etc/os-release is missing or unreadable; the distribution is unknown. Nexa \
                 still works where a backend is available."
                    .to_string(),
            );
        }
        if self.distribution.family == crate::distro::DistroFamily::Other && self.has_os_release {
            notices.push(format!(
                "`{}` is not a distribution Nexa has a family rule for; backend selection relies \
                 entirely on what is installed",
                self.distribution.summary()
            ));
        }
        if !self.architecture.matches_build_target() {
            notices.push(format!(
                "this binary was built for {} but the machine reports {}; packages are resolved \
                 for {}",
                self.architecture.build_target,
                self.architecture.machine,
                self.architecture.system()
            ));
        }
        match self.container {
            ContainerKind::None => {}
            ContainerKind::Wsl => notices.push(
                "running under Windows Subsystem for Linux; system services are managed by the \
                 Windows host"
                    .to_string(),
            ),
            ContainerKind::Chroot => notices.push(
                "this looks like a chroot: there is no init, and package-manager locks may belong \
                 to another system"
                    .to_string(),
            ),
            other => notices.push(format!(
                "running inside a {other:?} container; system-wide changes affect the container, \
                 not the host"
            )),
        }
        if self.init == InitSystem::None {
            notices.push(
                "no init system was detected; Nexa does not need one, and nothing it does here \
                 assumes a service manager"
                    .to_string(),
            );
        }
        if self.available_system_managers().next().is_none() {
            notices.push(
                "no package backend for system packages was found; Nexa can still read and verify \
                 repositories and manage its own AppImage store, but it cannot install or remove \
                 system packages here"
                    .to_string(),
            );
        }
        if !self.is_nixos() {
            // The sentence the whole milestone exists for. NixOS users get the module instead.
            notices.push(
                "this is not NixOS; Nix, when installed here, is used as an ordinary package \
                 manager and is not required"
                    .to_string(),
            );
        }
        if self.privilege.elevator.is_none() && !self.privilege.is_root {
            notices.push(
                "neither sudo nor doas was found, so Nexa cannot perform a privileged change even \
                 if a backend supports it"
                    .to_string(),
            );
        }
        notices
    }

    /// A short human description.
    #[must_use]
    pub fn summary(&self) -> String {
        crate::platform::describe(
            &self.distribution,
            &self.architecture,
            &self.libc,
            self.init,
            self.systemd,
        )
    }
}

/// Reads the machine. Injectable so tests can describe a machine that is not this one.
pub trait Sys: std::fmt::Debug + Send + Sync {
    /// Contents of `/etc/os-release`, if readable.
    fn os_release(&self) -> Option<OsRelease>;
    /// `uname -m`.
    fn machine(&self) -> String;
    /// libc of the running process.
    fn libc(&self) -> Libc;
    /// PID 1's name.
    fn pid1(&self) -> String;
    /// Whether this process is root.
    fn is_root(&self) -> bool;
    /// Elevation tool on `PATH`.
    fn elevator(&self) -> Option<Elevator>;
    /// Container markers.
    fn container(&self) -> ContainerKind;
    /// Filesystem root for tool resolution.
    fn root(&self) -> PathBuf;
}

/// The real machine.
#[derive(Debug, Default)]
pub struct LiveSys;

impl Sys for LiveSys {
    fn os_release(&self) -> Option<OsRelease> {
        OsRelease::load("/etc/os-release").ok()
    }

    fn machine(&self) -> String {
        command::first_line(Path::new("/usr/bin/uname"), &["-m"])
            .or_else(|| command::first_line(Path::new("uname"), &["-m"]))
            .unwrap_or_else(|| std::env::consts::ARCH.to_string())
    }

    fn libc(&self) -> Libc {
        Libc::detect()
    }

    fn pid1(&self) -> String {
        std::fs::read_to_string("/proc/1/comm")
            .map(|text| text.trim().to_string())
            .unwrap_or_default()
    }

    fn is_root(&self) -> bool {
        privilege::is_root()
    }

    fn elevator(&self) -> Option<Elevator> {
        privilege::elevator()
    }

    fn container(&self) -> ContainerKind {
        detect_container()
    }

    fn root(&self) -> PathBuf {
        PathBuf::from("/")
    }
}

/// Detect the environment kind from markers, not from the distribution name.
fn detect_container() -> ContainerKind {
    if std::env::var_os("WSL_DISTRO_NAME").is_some()
        || std::fs::read_to_string("/proc/version")
            .is_ok_and(|v| v.to_lowercase().contains("microsoft"))
    {
        return ContainerKind::Wsl;
    }
    if std::env::var_os("FLATPAK_ID").is_some() || Path::new("/.flatpak-info").exists() {
        return ContainerKind::Flatpak;
    }
    if std::env::var_os("SNAP").is_some()
        || Path::new("/snap").exists() && std::env::var_os("SNAP_NAME").is_some()
    {
        return ContainerKind::Snap;
    }
    if Path::new("/run/.containerenv").exists() || Path::new("/.dockerenv").exists() {
        return ContainerKind::Container;
    }
    // Fall back to PID 1: an `init` that is not systemd/openrc/runit in a filesystem without a
    // container marker is most likely a chroot.
    let pid1 = std::fs::read_to_string("/proc/1/comm").unwrap_or_default();
    match InitSystem::from_pid1(&pid1) {
        // A real init is a real init; whatever it is, this is not a chroot.
        InitSystem::Systemd
        | InitSystem::OpenRc
        | InitSystem::Runit
        | InitSystem::S6
        | InitSystem::Dinit
        | InitSystem::SysV
        | InitSystem::Upstart
        | InitSystem::Other => ContainerKind::None,
        // Nothing recognisable as PID 1: a container running a shell as PID 1, or a chroot.
        InitSystem::None => ContainerKind::Chroot,
    }
}

/// Runs detection against a [`Sys`] syscall surface.
#[derive(Debug)]
pub struct Detector {
    sys: Box<dyn Sys>,
}

impl Detector {
    /// Build a detector over the given syscall surface.
    #[must_use]
    pub fn new(sys: Box<dyn Sys>) -> Self {
        Self { sys }
    }

    /// Build a detector for the real machine.
    #[must_use]
    pub fn live() -> Self {
        Self::new(Box::new(LiveSys))
    }

    /// The privilege picture, from the injected `Sys` rather than from this process.
    ///
    /// Kept separate from [`Detector::detect`] so the test surface can say "this machine is
    /// unprivileged with no elevator" without being root.
    #[must_use]
    pub fn privilege(&self) -> Privilege {
        let is_root = self.sys.is_root();
        let elevator = self.sys.elevator();
        Privilege {
            is_root,
            elevator: if is_root { None } else { elevator },
            unprivileged_package_management: if is_root {
                false
            } else {
                privilege::detect().unprivileged_package_management
            },
        }
    }

    /// Detect.
    #[must_use]
    pub fn detect(&self) -> PlatformReport {
        let os_release = self.sys.os_release();
        let has_os_release = os_release.is_some();
        let distribution = os_release
            .as_ref()
            .map_or_else(Distribution::unknown, Distribution::from_os_release);
        let libc = self.sys.libc();
        let architecture = Architecture::new(&self.sys.machine(), libc.userland());
        let init = InitSystem::from_pid1(&self.sys.pid1());
        let systemd = InitSystem::detect_systemd(init);
        let privilege = self.privilege();
        let managers = discover::discover(&self.sys.root());
        let platform = Platform {
            distribution,
            architecture,
            libc,
            init,
            systemd,
            privilege,
            container: self.sys.container(),
            managers,
            has_os_release,
        };
        let notices = platform.notices();
        PlatformReport { platform, notices }
    }
}

impl Default for Detector {
    fn default() -> Self {
        Self::live()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::platform::Elevator;

    /// A machine described by a test.
    #[derive(Debug)]
    struct FakeSys {
        os_release: Option<&'static str>,
        machine: &'static str,
        libc: Libc,
        pid1: &'static str,
        root: PathBuf,
        container: ContainerKind,
        root_privileges: bool,
    }

    impl Default for FakeSys {
        fn default() -> Self {
            Self {
                os_release: None,
                machine: "x86_64",
                libc: Libc::from_interpreter("/lib64/ld-linux-x86-64.so.2"),
                pid1: "systemd",
                root: PathBuf::from("/nonexistent-nexa-test-root"),
                container: ContainerKind::None,
                root_privileges: false,
            }
        }
    }

    impl Sys for FakeSys {
        fn os_release(&self) -> Option<OsRelease> {
            self.os_release.map(OsRelease::parse)
        }
        fn machine(&self) -> String {
            self.machine.to_string()
        }
        fn libc(&self) -> Libc {
            self.libc.clone()
        }
        fn pid1(&self) -> String {
            self.pid1.to_string()
        }
        fn is_root(&self) -> bool {
            self.root_privileges
        }
        fn elevator(&self) -> Option<Elevator> {
            if self.root_privileges {
                None
            } else {
                Some(Elevator::Sudo)
            }
        }
        fn container(&self) -> ContainerKind {
            self.container
        }
        fn root(&self) -> PathBuf {
            self.root.clone()
        }
    }

    fn detect(sys: FakeSys) -> PlatformReport {
        Detector::new(Box::new(sys)).detect()
    }

    #[test]
    fn a_debian_machine_with_musl_is_reported_accurately() {
        let report = detect(FakeSys {
            os_release: Some("ID=debian\nVERSION_ID=\"12\"\nPRETTY_NAME=\"Debian GNU/Linux 12\"\n"),
            libc: Libc::from_interpreter("/lib/ld-musl-x86_64.so.1"),
            ..FakeSys::default()
        });
        assert_eq!(report.platform.distribution.id.as_deref(), Some("debian"));
        assert_eq!(
            report.platform.architecture.userland,
            crate::arch::Userland::Musl
        );
        assert_eq!(report.platform.architecture.triple(), "x86_64-linux-musl");
        // Debian with a musl userspace is unusual and says so, but is not an error.
        assert!(
            report
                .notices
                .iter()
                .any(|n| n.contains("no package backend")),
            "{:?}",
            report.notices
        );
        // AppImage is always "available" because Nexa is the manager, so the notice is about the
        // system managers specifically and must not be hidden by it.
        assert!(report.platform.available_managers().next().is_some());
        assert!(report.platform.available_system_managers().next().is_none());
    }

    #[test]
    fn nix_installed_is_not_nixos() {
        let report = detect(FakeSys {
            os_release: Some("ID=ubuntu\nID_LIKE=debian\n"),
            ..FakeSys::default()
        });
        assert!(!report.platform.is_nixos());
        assert!(!report.platform.has_nix());
    }

    #[test]
    fn nixos_is_recognised_by_declaration() {
        let report = detect(FakeSys {
            os_release: Some("ID=nixos\nID_LIKE=\"\"\n"),
            ..FakeSys::default()
        });
        assert!(report.platform.is_nixos());
    }

    #[test]
    fn no_os_release_is_unknown_and_says_why() {
        let report = detect(FakeSys::default());
        assert!(!report.platform.has_os_release);
        assert_eq!(
            report.platform.distribution.family,
            crate::distro::DistroFamily::Other
        );
        assert!(
            report
                .notices
                .iter()
                .any(|n| n.contains("/etc/os-release is missing"))
        );
    }

    #[test]
    fn a_chroot_is_noticed() {
        let report = detect(FakeSys {
            pid1: "",
            container: ContainerKind::Chroot,
            ..FakeSys::default()
        });
        assert_eq!(report.platform.init, InitSystem::None);
        assert!(report.notices.iter().any(|n| n.contains("chroot")));
        assert!(report.notices.iter().any(|n| n.contains("no init system")));
    }

    #[test]
    fn wsl_is_reported_as_wsl() {
        let report = detect(FakeSys {
            container: ContainerKind::Wsl,
            ..FakeSys::default()
        });
        assert!(
            report
                .notices
                .iter()
                .any(|n| n.contains("Windows Subsystem"))
        );
    }

    #[test]
    fn an_unknown_distribution_with_an_installed_manager_still_works() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("usr/bin")).unwrap();
        let tool = root.path().join("usr/bin/apk");
        std::fs::write(
            &tool,
            "#!/bin/sh\necho 'apk-tools 2.14.0, compiled for x86_64'\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();

        let report = detect(FakeSys {
            os_release: Some("ID=exotic\nPRETTY_NAME=\"Exotic Linux\"\n"),
            machine: "x86_64",
            root: root.path().to_path_buf(),
            ..FakeSys::default()
        });
        assert_eq!(
            report.platform.distribution.family,
            crate::distro::DistroFamily::Other
        );
        // `appimage` needs no tool, so it is always available; apk is here because the fake
        // root has one.
        assert!(
            report
                .platform
                .available_managers()
                .any(|m| m.backend == discover::BackendId::Apk)
        );
        assert!(
            report
                .notices
                .iter()
                .any(|n| n.contains("not a distribution Nexa has a family rule for"))
        );
    }

    #[test]
    fn an_emulated_userspace_is_reported() {
        let report = detect(FakeSys {
            machine: if cfg!(target_arch = "aarch64") {
                "x86_64"
            } else {
                "aarch64"
            },
            ..FakeSys::default()
        });
        assert!(!report.platform.architecture.matches_build_target());
        assert!(
            report
                .notices
                .iter()
                .any(|n| n.contains("this binary was built for"))
        );
    }

    #[test]
    fn privilege_is_reported_honestly() {
        let report = detect(FakeSys {
            root_privileges: false,
            ..FakeSys::default()
        });
        assert!(!report.platform.privilege.is_root);
        assert_eq!(report.platform.privilege.elevator, Some(Elevator::Sudo));

        let report = detect(FakeSys {
            root_privileges: true,
            ..FakeSys::default()
        });
        assert!(report.platform.privilege.is_root);
        assert_eq!(report.platform.privilege.elevator, None);
    }
}
