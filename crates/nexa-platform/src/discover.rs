//! Discovering the package managers that are actually installed.
//!
//! A manager is available when its program exists *and* answers its version probe. Both halves
//! matter: a dangling symlink on `PATH` and a half-removed package both leave a file behind, and
//! a backend that pretends to exist produces errors much later and much less clearly.
//!
//! Discovery never runs anything that changes state. Every probe here is a `--version` or an
//! equivalent read-only question.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::command;

/// The backends Nexa knows about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackendId {
    /// Nix (any installation: single-user, multi-user, or NixOS).
    Nix,
    /// Debian family: apt/dpkg.
    Apt,
    /// RPM family: dnf (or dnf5).
    Dnf,
    /// Arch family: pacman.
    Pacman,
    /// openSUSE: zypper.
    Zypper,
    /// Alpine: apk.
    Apk,
    /// Void Linux: xbps.
    Xbps,
    /// Gentoo: portage/emerge.
    Portage,
    /// Flatpak.
    Flatpak,
    /// Snap.
    Snap,
    /// AppImage: no system manager, but Nexa can own AppImages in the user's home.
    AppImage,
}

impl BackendId {
    /// Stable machine name, used in JSON, in config and in `--backend`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nix => "nix",
            Self::Apt => "apt",
            Self::Dnf => "dnf",
            Self::Pacman => "pacman",
            Self::Zypper => "zypper",
            Self::Apk => "apk",
            Self::Xbps => "xbps",
            Self::Portage => "portage",
            Self::Flatpak => "flatpak",
            Self::Snap => "snap",
            Self::AppImage => "appimage",
        }
    }

    /// Parse a name from configuration or a command line.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw.trim().to_ascii_lowercase().as_str() {
            "nix" => Self::Nix,
            "apt" | "apt-get" | "dpkg" => Self::Apt,
            "dnf" | "dnf5" | "yum" | "rpm" => Self::Dnf,
            "pacman" => Self::Pacman,
            "zypper" => Self::Zypper,
            "apk" => Self::Apk,
            "xbps" | "xbps-install" => Self::Xbps,
            "portage" | "emerge" => Self::Portage,
            "flatpak" => Self::Flatpak,
            "snap" | "snapd" => Self::Snap,
            "appimage" => Self::AppImage,
            _ => return None,
        })
    }

    /// Every backend, in the documented order (`nexa backend list` uses it).
    #[must_use]
    pub fn all() -> &'static [Self] {
        &[
            Self::Nix,
            Self::Apt,
            Self::Dnf,
            Self::Pacman,
            Self::Zypper,
            Self::Apk,
            Self::Xbps,
            Self::Portage,
            Self::Flatpak,
            Self::Snap,
            Self::AppImage,
        ]
    }

    /// Whether this backend manages *system* packages, as opposed to user-scoped applications.
    #[must_use]
    pub fn is_system_manager(self) -> bool {
        matches!(
            self,
            Self::Apt
                | Self::Dnf
                | Self::Pacman
                | Self::Zypper
                | Self::Apk
                | Self::Xbps
                | Self::Portage
                | Self::Nix
        )
    }
}

impl std::fmt::Display for BackendId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One executable belonging to a backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tool {
    /// Nexa's role name for this executable (`apt-get`, `dpkg`, …).
    pub name: String,
    /// Resolved path.
    pub path: PathBuf,
    /// Version string parsed from the tool's own output, when it printed one.
    pub version: Option<String>,
    /// The exact first line the tool printed, kept for `nexa backend info`.
    pub reported: Option<String>,
}

/// A backend and the tools that would let it work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manager {
    /// Which backend.
    pub backend: BackendId,
    /// Executables found.
    pub tools: Vec<Tool>,
    /// Why it is unavailable, when it is.
    pub unavailable: Option<String>,
}

impl Manager {
    /// Whether every required tool was found and answered.
    #[must_use]
    pub fn available(&self) -> bool {
        self.unavailable.is_none()
    }

    /// The primary tool.
    #[must_use]
    pub fn primary(&self) -> Option<&Tool> {
        self.tools.first()
    }

    /// A version to report.
    ///
    /// Not necessarily the primary tool's: xbps splits `--version` (which answers) from the
    /// programs that change state (which do not), and reporting "no version" for a working manager
    /// because the version lives one program over would be misleading. The first tool that
    /// answered is used, and the tool it came from is still visible in `tools`.
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        self.tools.iter().find_map(|tool| tool.version.as_deref())
    }
}

/// A probe: which executables to look for, which one answers a version question and how.
struct Spec {
    backend: BackendId,
    /// Required executables, primary first.
    programs: &'static [&'static str],
    /// Program used for the version probe (its index into `programs`), and the arguments.
    version_probe: usize,
    version_args: &'static [&'static str],
    /// Alternative names for the same tool, so `dnf5` and `emerge` are not reported missing just
    /// because the distribution renamed the executable. One alias stands in for one program.
    aliases: &'static [(&'static str, &'static str)],
}

const SPECS: &[Spec] = &[
    Spec {
        backend: BackendId::Nix,
        programs: &["nix", "nix-env"],
        version_probe: 0,
        version_args: &["--version"],
        aliases: &[],
    },
    Spec {
        backend: BackendId::Apt,
        programs: &["apt-get", "dpkg"],
        version_probe: 0,
        version_args: &["--version"],
        aliases: &[],
    },
    Spec {
        backend: BackendId::Dnf,
        programs: &["dnf", "rpm"],
        version_probe: 0,
        version_args: &["--version"],
        // dnf5 is a different program with the same role; `dnf5` is preferred where it is the
        // renamed binary of the same distribution.
        aliases: &[("dnf", "dnf5")],
    },
    Spec {
        backend: BackendId::Pacman,
        programs: &["pacman"],
        version_probe: 0,
        version_args: &["--version"],
        aliases: &[],
    },
    Spec {
        backend: BackendId::Zypper,
        programs: &["zypper", "rpm"],
        version_probe: 0,
        version_args: &["--version"],
        aliases: &[],
    },
    Spec {
        backend: BackendId::Apk,
        programs: &["apk"],
        version_probe: 0,
        version_args: &["--version"],
        aliases: &[],
    },
    Spec {
        backend: BackendId::Xbps,
        programs: &["xbps-install", "xbps-query"],
        version_probe: 1,
        version_args: &["--version"],
        aliases: &[],
    },
    Spec {
        backend: BackendId::Portage,
        programs: &["emerge"],
        version_probe: 0,
        version_args: &["--version"],
        aliases: &[],
    },
    Spec {
        backend: BackendId::Flatpak,
        programs: &["flatpak"],
        version_probe: 0,
        version_args: &["--version"],
        aliases: &[],
    },
    Spec {
        backend: BackendId::Snap,
        programs: &["snap"],
        version_probe: 0,
        version_args: &["version"],
        aliases: &[],
    },
];

/// Probe every backend once.
///
/// `root` is the filesystem root to resolve absolute tool locations against; tests pass a
/// temporary directory so discovery can be exercised without installing anything.
#[must_use]
pub fn discover(root: &Path) -> Vec<Manager> {
    SPECS
        .iter()
        .map(|spec| probe(spec, root))
        .chain(std::iter::once(Manager {
            // AppImage needs no system tool: `nexa` itself is the manager. It is available as
            // soon as there is a home directory to put applications in, which the CLI checks
            // separately.
            backend: BackendId::AppImage,
            tools: Vec::new(),
            unavailable: None,
        }))
        .collect()
}

fn alias_of(spec: &Spec, program: &str) -> Option<&'static str> {
    spec.aliases
        .iter()
        .find(|(canonical, _)| *canonical == program)
        .map(|(_, alias)| *alias)
}

fn probe(spec: &Spec, root: &Path) -> Manager {
    let mut tools = Vec::new();
    let mut missing = Vec::new();
    for program in spec.programs {
        // Prefer the canonical name; fall back to the distribution's alias and report it under
        // the canonical role, so a dnf5 machine is a dnf backend with a `dnf5` binary.
        let found = resolve(program, root).map(|path| ((*program).to_string(), path));
        let found = match found {
            Some(pair) => Some(pair),
            None => match alias_of(spec, program) {
                Some(alias) => resolve(alias, root).map(|path| (alias.to_string(), path)),
                None => None,
            },
        };
        match found {
            Some((name, path)) => tools.push(Tool {
                name,
                path,
                version: None,
                reported: None,
            }),
            None => missing.push(*program),
        }
    }
    let primary_missing = missing
        .first()
        .is_some_and(|name| Some(*name) == spec.programs.first().copied());
    if primary_missing {
        return Manager {
            backend: spec.backend,
            tools,
            unavailable: Some(format!(
                "`{}` is not installed",
                spec.programs.first().copied().unwrap_or("unknown")
            )),
        };
    }
    // Ask the version question. A tool that exists but cannot answer is reported as unavailable:
    // a file on PATH is not a working package manager.
    if let Some(tool) = tools.get_mut(spec.version_probe) {
        // The path and name are copied out before the match, so the borrow of `tools` ends here
        // and the failure arms can move the vector into the returned `Manager`.
        let path = tool.path.clone();
        let name = tool.name.clone();
        let outcome = command::run(&path, spec.version_args);
        match outcome {
            Some(outcome) if outcome.ok() => {
                let line = outcome
                    .stdout
                    .lines()
                    .next()
                    .map(str::trim)
                    .map(str::to_string);
                tool.version = line.as_deref().and_then(version_from_output);
                tool.reported = line;
            }
            Some(outcome) => {
                return Manager {
                    backend: spec.backend,
                    tools,
                    unavailable: Some(format!(
                        "`{name} {}` exited with status {}",
                        spec.version_args.join(" "),
                        outcome.status
                    )),
                };
            }
            None => {
                return Manager {
                    backend: spec.backend,
                    tools,
                    unavailable: Some(format!(
                        "`{}` is present but could not be executed",
                        path.display()
                    )),
                };
            }
        }
    }
    let unavailable = missing.first().map(|name| {
        format!("secondary tool `{name}` is not installed, so some operations are unavailable")
    });
    Manager {
        backend: spec.backend,
        tools,
        unavailable,
    }
}

/// Find a tool: `$PATH` first, then the usual absolute locations under `root`.
fn resolve(program: &str, root: &Path) -> Option<PathBuf> {
    if root == Path::new("/") {
        if let Some(found) = command::lookup(program) {
            return Some(found);
        }
    }
    for dir in ["usr/bin", "bin", "usr/sbin", "sbin", "usr/local/bin"] {
        let candidate = root.join(dir).join(program);
        if command::is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Pull a version out of a version banner.
///
/// Every manager answers slightly differently (`apt 2.6.1 (amd64)`, `Pacman v6.0.2 - libalpm
/// v13.0.2`, `apk-tools 2.13.1, compiled for x86_64`), so the rule is: the first token that
/// starts with a digit and contains a dot. Anything else is reported as "no version", never
/// invented.
#[must_use]
pub fn version_from_output(line: &str) -> Option<String> {
    line.split_whitespace()
        .map(|token| token.trim_start_matches(['v', 'V']))
        .find(|token| {
            token.chars().next().is_some_and(|c| c.is_ascii_digit()) && token.contains('.')
        })
        .map(|token| {
            token
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect()
        })
        .filter(|version: &String| !version.ends_with('.'))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    #[test]
    fn versions_are_read_from_real_manager_banners() {
        for (line, expected) in [
            ("apt 2.6.1 (amd64)", "2.6.1"),
            ("dnf5 version 5.1.17", "5.1.17"),
            ("Pacman v6.0.2 - libalpm v13.0.2", "6.0.2"),
            ("zypper 1.14.68", "1.14.68"),
            ("apk-tools 2.13.1, compiled for x86_64", "2.13.1"),
            ("xbps-query 0.59", "0.59"),
            (
                "Portage 3.0.49 (python 3.11.6-final-0, gcc-12.2.1)",
                "3.0.49",
            ),
            ("Flatpak 1.14.4", "1.14.4"),
            ("snap 2.61.2", "2.61.2"),
            ("nix (Nix) 2.24.9", "2.24.9"),
            ("emerge 3.0", "3.0"),
        ] {
            assert_eq!(
                version_from_output(line).as_deref(),
                Some(expected),
                "{line}"
            );
        }
    }

    #[test]
    fn a_banner_without_a_version_yields_none() {
        assert_eq!(version_from_output(""), None);
        assert_eq!(version_from_output("command not found"), None);
        assert_eq!(version_from_output("version"), None);
        // A bare integer is not a version: `2` would be a number of something else.
        assert_eq!(version_from_output("built 2 ways"), None);
    }

    #[test]
    fn backend_names_round_trip() {
        for backend in BackendId::all() {
            assert_eq!(
                BackendId::parse(backend.as_str()),
                Some(*backend),
                "{backend}"
            );
        }
        assert_eq!(BackendId::parse("apt-get"), Some(BackendId::Apt));
        assert_eq!(BackendId::parse("emerge"), Some(BackendId::Portage));
        assert_eq!(BackendId::parse("dnf5"), Some(BackendId::Dnf));
        assert_eq!(BackendId::parse("nothing"), None);
    }

    #[test]
    fn a_tool_that_cannot_answer_makes_the_backend_unavailable() {
        // `false` exits 1 without printing anything: present, executable, useless.
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("usr/bin")).unwrap();
        let tool = root.path().join("usr/bin/apk");
        std::fs::write(&tool, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();

        let managers = discover(root.path());
        let apk = managers
            .iter()
            .find(|manager| manager.backend == BackendId::Apk)
            .unwrap();
        assert!(!apk.available());
        assert!(apk.unavailable.as_deref().unwrap().contains("status 1"));
    }

    #[test]
    fn a_working_tool_is_reported_with_its_version() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("usr/bin")).unwrap();
        let tool = root.path().join("usr/bin/pacman");
        std::fs::write(&tool, "#!/bin/sh\necho 'Pacman v6.0.2 - libalpm v13.0.2'\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();

        let managers = discover(root.path());
        let pacman = managers
            .iter()
            .find(|manager| manager.backend == BackendId::Pacman)
            .unwrap();
        assert!(pacman.available(), "{pacman:?}");
        assert_eq!(pacman.version(), Some("6.0.2"));
    }

    #[test]
    fn a_version_found_on_a_secondary_tool_is_still_reported() {
        // Void's `xbps-install` has no `--version`; `xbps-query` answers. The backend is usable and
        // its version is known, so reporting "no version" would be a false blank.
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("usr/bin")).unwrap();
        for (name, body) in [
            (
                "xbps-install",
                "#!/bin/sh\ncase \"$1\" in --version) exit 1;; esac\nexit 0\n",
            ),
            (
                "xbps-query",
                "#!/bin/sh\necho 'XBPS: 0.60.7 API: 20250629 GIT: UNSET'\n",
            ),
        ] {
            let tool = root.path().join("usr/bin").join(name);
            std::fs::write(&tool, body).unwrap();
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let managers = discover(root.path());
        let xbps = managers
            .iter()
            .find(|manager| manager.backend == BackendId::Xbps)
            .unwrap();
        assert!(xbps.available(), "{xbps:?}");
        assert_eq!(xbps.version(), Some("0.60.7"));
    }

    #[test]
    fn a_renamed_binary_is_found_through_its_alias_and_reported_by_its_alias() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("usr/bin")).unwrap();
        for (name, banner) in [
            ("dnf5", "dnf5 version 5.1.17"),
            ("rpm", "RPM version 4.19.1"),
        ] {
            let tool = root.path().join("usr/bin").join(name);
            std::fs::write(&tool, format!("#!/bin/sh\necho '{banner}'\n")).unwrap();
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let managers = discover(root.path());
        let dnf = managers
            .iter()
            .find(|manager| manager.backend == BackendId::Dnf)
            .unwrap();
        assert!(dnf.available(), "{dnf:?}");
        assert_eq!(dnf.version(), Some("5.1.17"));
        // The tool is reported under the name that actually exists, not the one that was hoped for.
        assert_eq!(dnf.primary().map(|tool| tool.name.as_str()), Some("dnf5"));
    }

    #[test]
    fn a_missing_primary_tool_is_named_in_the_reason() {
        let root = tempfile::tempdir().unwrap();
        let managers = discover(root.path());
        let apt = managers
            .iter()
            .find(|manager| manager.backend == BackendId::Apt)
            .unwrap();
        assert!(!apt.available());
        assert_eq!(
            apt.unavailable.as_deref(),
            Some("`apt-get` is not installed")
        );
    }

    #[test]
    fn a_missing_secondary_tool_does_not_hide_the_backend() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("usr/bin")).unwrap();
        let tool = root.path().join("usr/bin/apt-get");
        std::fs::write(&tool, "#!/bin/sh\necho 'apt 2.6.1 (amd64)'\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();

        let managers = discover(root.path());
        let apt = managers
            .iter()
            .find(|manager| manager.backend == BackendId::Apt)
            .unwrap();
        assert!(
            !apt.available(),
            "dpkg is missing, so install/remove cannot work"
        );
        assert!(apt.unavailable.as_deref().unwrap().contains("dpkg"));
    }

    #[test]
    fn every_backend_is_discovered_exactly_once() {
        let root = tempfile::tempdir().unwrap();
        let managers = discover(root.path());
        assert_eq!(managers.len(), BackendId::all().len());
        for backend in BackendId::all() {
            assert_eq!(
                managers.iter().filter(|m| m.backend == *backend).count(),
                1,
                "{backend}"
            );
        }
        // AppImage needs no tool, so it is always available.
        assert!(
            managers
                .iter()
                .find(|m| m.backend == BackendId::AppImage)
                .unwrap()
                .available()
        );
    }
}
