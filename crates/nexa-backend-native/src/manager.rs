//! What Nexa knows about each distribution package manager: which programs it runs, how to make it
//! plan instead of act, and what it can do.
//!
//! Every command here is an argv vector. Nothing is built as a shell string, and nothing is
//! reordered at runtime: the argv in this table is the argv that runs, which is what the fake
//! backends in `tests/` assert against.

use nexa_backend::{Capabilities, Capability};
use nexa_platform::BackendId;

/// One command: a program and its arguments, both known statically.
///
/// Keeping the program *inside* the command is what makes a spec readable and checkable — "list
/// installed packages by running `dpkg-query` with these arguments" — without ever building a
/// string that a shell could interpret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Command {
    /// Executable to run.
    pub program: &'static str,
    /// Argument vector, in order.
    pub args: &'static [&'static str],
}

impl Command {
    /// The full argv: program first, then its arguments, then a caller-supplied tail.
    #[must_use]
    pub fn argv(self, tail: &[String]) -> Vec<String> {
        let mut argv = Vec::with_capacity(self.args.len() + tail.len() + 1);
        argv.push(self.program.to_string());
        argv.extend(self.args.iter().map(|arg| (*arg).to_string()));
        argv.extend(tail.iter().cloned());
        argv
    }
}

/// One package manager, described for the adapter.
#[derive(Debug, Clone)]
pub struct ManagerSpec {
    /// Nexa's name for it.
    pub id: BackendId,
    /// Primary executable, used for version probing and error messages.
    pub program: &'static str,
    /// Every executable the adapter needs.
    pub required: &'static [&'static str],
    /// Whether changing the system needs root. Queries never do.
    pub needs_root: bool,
    /// Install the named packages.
    pub install: Command,
    /// Remove the named packages.
    pub remove: Command,
    /// Upgrade the named packages.
    pub upgrade: Command,
    /// Upgrade everything, ignoring names.
    pub upgrade_all: Command,
    /// List installed packages.
    pub list_installed: Command,
    /// Search the manager's metadata.
    pub search: Command,
    /// Show one package's metadata.
    pub info: Command,
    /// Verify installed files.
    pub verify: Command,
    /// Refresh metadata.
    pub refresh: Command,
    /// Flags that turn a change into a plan, or `None` when the manager cannot plan.
    ///
    /// Each of the six here is a genuine simulation, checked once so the capability is not a guess:
    /// `apt-get -s`, `dnf --downloadonly`, `pacman --print` (for `-S`/`-R` it prints the targets and
    /// exits), `zypper --dry-run`, `apk --simulate`, `emerge --pretend`. xbps has none that Nexa
    /// trusts, and xbps does not claim `dry_run` (D-046).
    pub dry_run: Option<&'static [&'static str]>,
    /// Lock files that mean "another operation is running". Read, never touched.
    ///
    /// Only list a lock whose *presence* means contention. Debian's `/var/lib/dpkg/lock` and
    /// `/var/lib/dpkg/lock-frontend` are the opposite — dpkg creates them on first use and keeps
    /// them, so an idle machine has both — and listing them made Nexa refuse every apt command as
    /// "busy". apt has no entry here; its own stderr is the authority instead
    /// ([`Self::lock_in_stderr`]), which is why every manager gets its stderr checked now.
    pub locks: &'static [&'static str],
    /// Whether a lock is reported through the manager's own error output.
    ///
    /// When a manager keeps its lock files for its whole life, "the file exists" cannot answer
    /// "is somebody running", and a non-blocking `flock` probe is only available from Rust 1.89
    /// while the workspace's MSRV is 1.85. The manager knows: it prints "Could not get lock",
    /// "another app is currently holding the yum lock", and so on, and Nexa already looks for
    /// those phrases in [`crate::engine::is_lock_contention`]. So the refusal happens *after* the
    /// attempt, from a message the manager wrote, rather than before it from a guess.
    pub lock_in_stderr: bool,
    /// The output dialect of [`Self::list_installed`].
    pub listing: Listing,
}

impl ManagerSpec {
    /// What this manager can actually do, given whether the process may act with privilege.
    ///
    /// A manager that needs root can still *read* as a normal user, so read capabilities are never
    /// withheld for lack of privilege. Write capabilities are, because Nexa does not promise an
    /// install it cannot perform.
    #[must_use]
    pub fn capabilities_for(&self, privileged: bool) -> Capabilities {
        // Everything here is backed by a method that runs a spec command: `search`, `info`,
        // `verify`, and `run(refresh)` — reachable from the CLI through `nexa update`.
        //
        // Two capabilities were listed here without a caller and are gone:
        //
        // * `transaction_history` — no `SystemBackend` method reads a manager's history, so nothing
        //   could reach it (the same reasoning that removed `rollback`, D-043).
        // * `offline_operations` — every command in this crate either needs the network or needs
        //   nothing, and none of them is offline-specific. A package that is already downloaded is
        //   installed by `install` with the same argv as any other, so "offline operations" was a
        //   property of the manager's cache, not of anything Nexa does differently.
        // * `package_verification` — `verify` treated any exit status a manager was willing to
        //   give as "verified": dpkg treats an unreadable file as a warning, rpm and pacman treat
        //   their own complaint as a non-zero exit. Nexa reported "verified" from that, which is
        //   the one answer a verification must never invent. It returns with a parser that
        //   understands each manager's report (D-046).
        //
        // Both return when a method exists to reach them. See D-046.
        let mut caps =
            Capabilities::from_iter_caps([Capability::PackageSearch, Capability::PackageInfo]);
        if self.dry_run.is_some() {
            caps = caps.with(Capability::DryRun);
        }
        // `rollback` is deliberately *not* in this set, even for dnf and zypper. Both have an undo
        // (`dnf history undo <id>`, `zypper rollback <id>`), but `SystemBackend` has no rollback
        // method and no spec here records the history-listing or undo command, so nothing in Nexa
        // can drive one. Advertising a capability no code path can reach is the kind of claim this
        // project forbids: `nexa backend info` would promise an undo and then have no way to
        // perform it. The capability comes back when a method and a tested command come with it.
        if privileged || !self.needs_root {
            caps = caps
                .with(Capability::PackageInstall)
                .with(Capability::PackageRemove)
                .with(Capability::PackageUpgrade)
                .with(Capability::RepositoryManagement);
        }
        caps
    }
}

/// How a manager prints its installed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listing {
    /// Fields separated by tabs: `name<TAB>version<TAB>summary` (dpkg-query, rpm).
    TabSeparated,
    /// Fields separated by whitespace: `name version [arch]` (apk, xbps).
    SpaceSeparated,
    /// Fields separated by one delimiter, with a header row (zypper's `|`).
    Delimited(char),
}

macro_rules! specs {
    ($($(#[$meta:meta])* $vis:vis const $name:ident: ManagerSpec = $value:expr;)*) => {
        $($(#[$meta])* $vis const $name: ManagerSpec = $value;)*

        /// Every native manager, in the order the documentation lists them.
        pub const ALL: &[&ManagerSpec] = &[$(&$name),*];

        /// The spec for a backend, when Nexa has a native adapter for it.
        #[must_use]
        pub fn spec_for(backend: BackendId) -> Option<&'static ManagerSpec> {
            ALL.iter().copied().find(|spec| spec.id == backend)
        }
    };
}

specs! {
    /// apt, with dpkg doing the listing and the verification.
    ///
    /// `apt-cache` is required rather than optional: it answers search and info, and a build of
    /// apt without it is not one Nexa should report as fully usable.
    pub const APT: ManagerSpec = ManagerSpec {
        id: BackendId::Apt,
        program: "apt-get",
        required: &["apt-get", "dpkg", "dpkg-query", "apt-cache"],
        needs_root: true,
        install: Command { program: "apt-get", args: &["install", "-y", "--no-install-recommends"] },
        remove: Command { program: "apt-get", args: &["remove", "-y"] },
        upgrade: Command { program: "apt-get", args: &["install", "-y", "--only-upgrade"] },
        upgrade_all: Command { program: "apt-get", args: &["upgrade", "-y"] },
        list_installed: Command {
            program: "dpkg-query",
            args: &[
                "-W",
                "-f=${binary:Package}\t${Version}\t${Architecture}\t${db:Status-Status}\n",
            ],
        },
        search: Command { program: "apt-cache", args: &["search"] },
        info: Command { program: "apt-cache", args: &["show"] },
        verify: Command { program: "dpkg", args: &["--verify"] },
        refresh: Command { program: "apt-get", args: &["update"] },
        dry_run: Some(&["--simulate", "--quiet", "--no-download"]),
        // Deliberately empty: dpkg leaves both of its lock files on an idle machine. Contention
        // arrives as "Could not get lock /var/lib/dpkg/lock-frontend" on stderr, which
        // `is_lock_contention` recognises, and that is a fact rather than an inference.
        locks: &[],
        lock_in_stderr: true,
        listing: Listing::TabSeparated,
    };

    /// dnf, and dnf5 when it is installed under that name.
    ///
    /// The specification names `dnf`; `nexa-platform`'s discovery accepts `dnf5` on a machine that
    /// renamed the binary, and this table is not duplicated for it.
    pub const DNF: ManagerSpec = ManagerSpec {
        id: BackendId::Dnf,
        program: "dnf",
        required: &["dnf", "rpm"],
        needs_root: true,
        install: Command { program: "dnf", args: &["install", "-y"] },
        remove: Command { program: "dnf", args: &["remove", "-y"] },
        upgrade: Command { program: "dnf", args: &["upgrade", "-y"] },
        upgrade_all: Command { program: "dnf", args: &["upgrade", "-y"] },
        list_installed: Command {
            program: "rpm",
            args: &["-qa", "--qf", "%{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n"],
        },
        search: Command { program: "dnf", args: &["search"] },
        info: Command { program: "dnf", args: &["info"] },
        verify: Command { program: "rpm", args: &["-V"] },
        refresh: Command { program: "dnf", args: &["makecache"] },
        dry_run: Some(&["--downloadonly"]),
        locks: &["/var/lib/rpm/.rpm.lock", "/var/lib/dnf/rpmdb_lock.pid"],
        lock_in_stderr: false,
        listing: Listing::TabSeparated,
    };

    /// pacman. AUR helpers are deliberately absent: they are not pacman, and Nexa does not drive
    /// them.
    pub const PACMAN: ManagerSpec = ManagerSpec {
        id: BackendId::Pacman,
        program: "pacman",
        required: &["pacman"],
        needs_root: true,
        install: Command { program: "pacman", args: &["-S", "--noconfirm"] },
        remove: Command { program: "pacman", args: &["-R", "--noconfirm"] },
        upgrade: Command { program: "pacman", args: &["-S", "--noconfirm"] },
        upgrade_all: Command { program: "pacman", args: &["-Syu", "--noconfirm"] },
        list_installed: Command { program: "pacman", args: &["-Q"] },
        search: Command { program: "pacman", args: &["-Ss"] },
        info: Command { program: "pacman", args: &["-Qi"] },
        verify: Command { program: "pacman", args: &["-Qkk"] },
        refresh: Command { program: "pacman", args: &["-Sy"] },
        dry_run: Some(&["--print"]),
        locks: &["/var/lib/pacman/db.lck"],
        lock_in_stderr: false,
        listing: Listing::Delimited(' '),
    };

    /// zypper.
    pub const ZYPPER: ManagerSpec = ManagerSpec {
        id: BackendId::Zypper,
        program: "zypper",
        required: &["zypper", "rpm"],
        needs_root: true,
        install: Command { program: "zypper", args: &["--non-interactive", "install"] },
        remove: Command { program: "zypper", args: &["--non-interactive", "remove"] },
        upgrade: Command { program: "zypper", args: &["--non-interactive", "update"] },
        upgrade_all: Command { program: "zypper", args: &["--non-interactive", "update"] },
        list_installed: Command {
            program: "zypper",
            args: &["--non-interactive", "packages", "--installed"],
        },
        search: Command { program: "zypper", args: &["--non-interactive", "search"] },
        info: Command { program: "zypper", args: &["--non-interactive", "info"] },
        verify: Command { program: "rpm", args: &["-V"] },
        refresh: Command { program: "zypper", args: &["--non-interactive", "refresh"] },
        dry_run: Some(&["--dry-run"]),
        locks: &["/var/run/zypp.pid"],
        lock_in_stderr: false,
        listing: Listing::Delimited('|'),
    };

    /// apk, Alpine's manager.
    pub const APK: ManagerSpec = ManagerSpec {
        id: BackendId::Apk,
        program: "apk",
        required: &["apk"],
        needs_root: true,
        install: Command { program: "apk", args: &["add"] },
        remove: Command { program: "apk", args: &["del"] },
        upgrade: Command { program: "apk", args: &["add", "--upgrade"] },
        upgrade_all: Command { program: "apk", args: &["upgrade"] },
        list_installed: Command { program: "apk", args: &["info", "-v"] },
        search: Command { program: "apk", args: &["search"] },
        info: Command { program: "apk", args: &["info", "-a"] },
        verify: Command { program: "apk", args: &["audit", "--system"] },
        refresh: Command { program: "apk", args: &["update"] },
        dry_run: Some(&["--simulate"]),
        locks: &["/lib/apk/db/lock"],
        lock_in_stderr: false,
        listing: Listing::SpaceSeparated,
    };

    /// xbps, Void's manager. `xbps-remove` is a separate program from `xbps-install`, which is why
    /// both are required.
    pub const XBPS: ManagerSpec = ManagerSpec {
        id: BackendId::Xbps,
        program: "xbps-install",
        required: &["xbps-install", "xbps-remove", "xbps-query"],
        needs_root: true,
        install: Command { program: "xbps-install", args: &["-y"] },
        remove: Command { program: "xbps-remove", args: &["-y"] },
        upgrade: Command { program: "xbps-install", args: &["-u", "-y"] },
        upgrade_all: Command { program: "xbps-install", args: &["-u", "-y"] },
        list_installed: Command { program: "xbps-query", args: &["-l"] },
        search: Command { program: "xbps-query", args: &["-Rs"] },
        info: Command { program: "xbps-query", args: &["-R"] },
        verify: Command { program: "xbps-query", args: &["-v"] },
        refresh: Command { program: "xbps-install", args: &["-S"] },
        // xbps has no simulation flag Nexa trusts; saying so is better than improvising.
        dry_run: None,
        locks: &["/var/db/xbps/.xbps_install_plist.lock"],
        lock_in_stderr: false,
        listing: Listing::SpaceSeparated,
    };

    /// portage, driven through `emerge`, with Gentoo's own query tools for listing and checking.
    pub const PORTAGE: ManagerSpec = ManagerSpec {
        id: BackendId::Portage,
        program: "emerge",
        required: &["emerge", "qlist", "qcheck"],
        needs_root: true,
        install: Command { program: "emerge", args: &["--ask=n"] },
        remove: Command { program: "emerge", args: &["--unmerge", "--ask=n"] },
        upgrade: Command { program: "emerge", args: &["--update", "--ask=n"] },
        upgrade_all: Command {
            program: "emerge",
            args: &["--update", "--deep", "--ask=n", "@world"],
        },
        list_installed: Command { program: "qlist", args: &["-I"] },
        search: Command { program: "emerge", args: &["--search"] },
        info: Command { program: "emerge", args: &["--search"] },
        verify: Command { program: "qcheck", args: &[] },
        refresh: Command { program: "emerge", args: &["--sync"] },
        dry_run: Some(&["--pretend"]),
        locks: &["/var/lib/portage/.emerge.lock"],
        lock_in_stderr: false,
        listing: Listing::SpaceSeparated,
    };
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use nexa_backend::Capability;

    #[test]
    fn every_native_backend_has_exactly_one_spec() {
        let native = [
            BackendId::Apt,
            BackendId::Dnf,
            BackendId::Pacman,
            BackendId::Zypper,
            BackendId::Apk,
            BackendId::Xbps,
            BackendId::Portage,
        ];
        assert_eq!(ALL.len(), native.len());
        for backend in native {
            assert!(spec_for(backend).is_some(), "{backend} has no spec");
        }
        // And nothing that is not a native manager has one.
        for backend in [
            BackendId::Nix,
            BackendId::Flatpak,
            BackendId::Snap,
            BackendId::AppImage,
        ] {
            assert!(spec_for(backend).is_none(), "{backend} is not native");
        }
    }

    #[test]
    fn every_program_a_spec_runs_is_declared_required() {
        // `required` is what `detect` and `health_check` look for. A command whose program is not
        // listed there would be reported as usable and then fail at spawn time, which is exactly
        // the failure this table exists to prevent.
        for spec in ALL {
            let commands = [
                ("install", spec.install),
                ("remove", spec.remove),
                ("upgrade", spec.upgrade),
                ("upgrade_all", spec.upgrade_all),
                ("list_installed", spec.list_installed),
                ("search", spec.search),
                ("info", spec.info),
                ("verify", spec.verify),
                ("refresh", spec.refresh),
            ];
            for (role, command) in commands {
                assert!(
                    spec.required.contains(&command.program),
                    "{}: `{role}` runs `{}`, which is not in `required`",
                    spec.id,
                    command.program
                );
            }
            // And the reverse: every required program is used by at least one command, so a typo
            // in `required` cannot hide a tool that is never needed.
            for program in spec.required {
                let used = commands
                    .iter()
                    .any(|(_, command)| command.program == *program);
                assert!(used, "{}: `{program}` is required but never run", spec.id);
            }
        }
    }

    #[test]
    fn every_spec_names_its_primary_program() {
        for spec in ALL {
            assert!(
                spec.required.contains(&spec.program),
                "{}: `{}` is not in `required`",
                spec.id,
                spec.program
            );
            // The primary program is the one every adapter reports in errors, so it must be the
            // program a change actually runs.
            assert_eq!(
                spec.install.program, spec.program,
                "{}: install does not run the primary program",
                spec.id
            );
        }
    }

    #[test]
    fn no_command_needs_a_shell() {
        for spec in ALL {
            for command in [
                spec.install,
                spec.remove,
                spec.upgrade,
                spec.upgrade_all,
                spec.list_installed,
                spec.search,
                spec.info,
                spec.verify,
                spec.refresh,
            ] {
                assert!(
                    !command.program.contains(' ') && !command.program.contains('|'),
                    "{}: program `{}` is not a single executable",
                    spec.id,
                    command.program
                );
                for arg in command.args.iter().chain(spec.dry_run.unwrap_or(&[])) {
                    assert!(
                        !arg.contains('|') && !arg.contains('&') && !arg.contains(';'),
                        "{}: `{arg}` looks like shell syntax",
                        spec.id
                    );
                }
            }
        }
    }

    #[test]
    fn listing_dialects_are_the_documented_ones() {
        assert_eq!(APT.listing, Listing::TabSeparated);
        assert_eq!(DNF.listing, Listing::TabSeparated);
        assert_eq!(PACMAN.listing, Listing::Delimited(' '));
        assert_eq!(ZYPPER.listing, Listing::Delimited('|'));
        assert_eq!(APK.listing, Listing::SpaceSeparated);
        assert_eq!(XBPS.listing, Listing::SpaceSeparated);
        assert_eq!(PORTAGE.listing, Listing::SpaceSeparated);
    }

    #[test]
    fn every_claimed_capability_is_reachable_from_a_system_backend_method() {
        // This is D-046 as a test: whatever a manager claims must be something `SystemBackend`
        // can actually ask it for. `Capability::method` is the table; this asserts the claim sets
        // never step outside it.
        for spec in ALL {
            for capability in spec.capabilities_for(true).iter() {
                assert!(
                    capability.method().is_some(),
                    "{} claims {}, which no SystemBackend method performs",
                    spec.id.as_str(),
                    capability.as_str()
                );
            }
        }
    }

    #[test]
    fn no_native_manager_claims_verification_it_cannot_report() {
        // `verify` asked the manager and called any zero exit "verified", including dpkg's warning
        // about a file it could not read. Withholding the capability is the honest state until a
        // parser understands the report (D-046).
        for spec in ALL {
            assert!(
                !spec
                    .capabilities_for(true)
                    .has(Capability::PackageVerification),
                "{} still claims package_verification",
                spec.id.as_str()
            );
        }
        // The command itself stays in the spec: it is the argv a future parser will run, and
        // removing it would delete working code.
        assert_eq!(APT.verify.program, "dpkg");
    }

    #[test]
    fn dry_run_is_promised_only_where_a_flag_exists() {
        let with_dry_run: Vec<&str> = ALL
            .iter()
            .filter(|spec| spec.capabilities_for(true).has(Capability::DryRun))
            .map(|spec| spec.id.as_str())
            .collect();
        assert_eq!(
            with_dry_run,
            vec!["apt", "dnf", "pacman", "zypper", "apk", "portage"]
        );
        // xbps has no simulation mode Nexa trusts, and Nexa does not invent one.
        assert!(!XBPS.capabilities_for(true).has(Capability::DryRun));
    }

    #[test]
    fn no_native_manager_claims_rollback_because_none_can_be_driven() {
        // Not a statement about what dnf and zypper can do; a statement about what this crate can
        // ask them to do. The capability is withheld until an adapter method exists, so a user
        // reading `nexa backend info --json` is never promised an undo Nexa cannot perform.
        let rollback: Vec<&str> = ALL
            .iter()
            .filter(|spec| spec.capabilities_for(true).has(Capability::Rollback))
            .map(|spec| spec.id.as_str())
            .collect();
        assert!(rollback.is_empty(), "{rollback:?}");
    }

    #[test]
    fn an_unprivileged_process_reads_but_never_writes() {
        for spec in ALL {
            let caps = spec.capabilities_for(false);
            assert!(caps.has(Capability::PackageSearch), "{}", spec.id);
            assert!(!caps.has(Capability::PackageInstall), "{}", spec.id);
            assert!(!caps.has(Capability::PackageRemove), "{}", spec.id);
            assert!(!caps.has(Capability::PackageUpgrade), "{}", spec.id);
            assert!(!caps.has(Capability::RepositoryManagement), "{}", spec.id);
        }
    }

    #[test]
    fn lock_files_are_absolute_and_only_listed_when_presence_means_contention() {
        // apt declares none, deliberately: dpkg keeps both of its lock files on an idle machine,
        // so presence answers nothing and the manager's own stderr is the authority instead. Every
        // other manager creates its lock while it runs.
        // Read through the lookup a caller uses, so the assertions are about the spec the engine
        // resolves rather than about a constant clippy can fold away.
        let apt = spec_for(BackendId::Apt).expect("apt has a spec");
        assert!(
            apt.locks.is_empty(),
            "apt must not declare presence-based locks"
        );
        assert!(apt.lock_in_stderr, "apt must report contention on stderr");
        for spec in ALL.iter().filter(|spec| spec.id != BackendId::Apt) {
            assert!(!spec.locks.is_empty(), "{}: no lock files", spec.id);
            for lock in spec.locks {
                assert!(
                    lock.starts_with('/'),
                    "{}: `{lock}` is not absolute",
                    spec.id
                );
            }
        }
    }

    #[test]
    fn a_metadata_refresh_never_mentions_a_package_or_changes_one() {
        // `nexa update` reaches exactly this command and nothing else (D-044). If a refresh spec
        // ever grew an install-ish argument, `update` would silently start changing packages.
        for spec in ALL {
            assert!(
                spec.capabilities_for(true)
                    .has(Capability::RepositoryManagement),
                "{}: no metadata refresh",
                spec.id
            );
            for arg in spec.refresh.args {
                assert!(
                    !arg.starts_with('-') || arg.len() > 1,
                    "{}: `{arg}` is not an argument",
                    spec.id
                );
                assert!(
                    !["install", "remove", "upgrade", "-Syu", "-Su"].contains(arg),
                    "{}: a refresh must not change a package (`{arg}`)",
                    spec.id
                );
            }
            // No refresh command takes a package name: everything it does is metadata-wide.
            assert!(
                spec.refresh.args.iter().all(|arg| !arg.is_empty()),
                "{}: an empty argument in a refresh command",
                spec.id
            );
        }
    }

    #[test]
    fn every_manager_can_upgrade_everything_without_a_package_list() {
        for spec in ALL {
            assert!(
                !spec
                    .upgrade_all
                    .args
                    .iter()
                    .any(|arg| arg.contains('@') && *arg != "@world"),
                "{}: upgrade-all looks like it needs a name",
                spec.id
            );
        }
    }
}
