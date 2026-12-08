//! Fake package managers that are real programs, driven through the real adapter.
//!
//! Each fake is a `/bin/sh` script that records the argv it was given and prints the same shape of
//! output its manager prints. The adapter does not know it is talking to a fake: it resolves the
//! program, spawns it, reads its stdout, and interprets its exit status. So what these
//! tests verify is the actual code path — argv construction, output parsing, exit-code handling,
//! lock detection — rather than a mocked-out stand-in for it.
//!
//! They are not integration tests against a real package manager, and nothing here is presented as
//! one. A machine without `/bin/sh` cannot run them; that is the only assumption made.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use nexa_backend::{BackendError, Confirmation, SystemBackend, SystemRequest};
use nexa_backend_native::{EngineConfig, ManagerBackend, NativeBackendConfig, Root, backend_for};
use nexa_platform::BackendId;

/// A throwaway directory of fake managers, used as an engine search path.
struct FakeBin {
    dir: tempfile::TempDir,
}

impl FakeBin {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().expect("tempdir"),
        }
    }

    /// Install a script named `program`.
    /// Install a script named `program`.
    ///
    /// Renamed into place rather than written directly: an executable that another test thread
    /// forks while it is still open for writing makes the child's `exec` fail with `ETXTBSY`.
    fn install(&self, program: &str, body: &str) -> &Self {
        let path = self.dir.path().join(program);
        let staging = self.dir.path().join(format!(".{program}.staged"));
        std::fs::write(&staging, format!("#!/bin/sh\n{body}\n")).expect("write fake");
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        std::fs::rename(&staging, &path).expect("install fake");
        self
    }

    /// The recorded argv of the most recent invocation of `program`.
    ///
    /// Arguments are recorded NUL-separated: package managers take format strings that contain
    /// literal newlines and tabs (`dpkg-query -f`), so a line-oriented log would split one argument
    /// into several and the assertion would fail for the wrong reason.
    fn argv_of(&self, program: &str) -> Vec<String> {
        let log = self.dir.path().join(format!("{program}.argv"));
        let text = std::fs::read_to_string(log).expect("argv log");
        text.split('\0')
            .filter(|arg| !arg.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// An engine configuration that resolves programs from this directory.
    ///
    /// The search path is per-engine, not the process `PATH`: mutating `PATH` is global, races
    /// between tests, and is unsafe in the 2024 edition.
    fn config(&self, privileged: bool) -> EngineConfig {
        EngineConfig {
            privileged,
            // Re-rooted, so a lock file on the test host can never affect the result.
            root: Root::at(self.dir.path().join("root")),
            search_paths: vec![self.dir.path().to_path_buf()],
            ..EngineConfig::default()
        }
    }
}

fn apt_with(fake: &FakeBin) -> ManagerBackend {
    // dpkg-query and apt-cache also record their argv: the point of these tests is the exact
    // command, and a fake that answered without logging would hide a wrong argument list.
    let listing = dpkg_listing(fake);
    fake.install(
        "apt-get",
        &log_and_echo("apt-get", "Reading package lists..."),
    )
    .install("dpkg", "exit 0")
    .install(
        "dpkg-query",
        &format!("{}cat '{}'", record_argv("dpkg-query"), listing.display()),
    )
    .install(
        "apt-cache",
        &format!(
            "{}echo 'firefox-esr - Mozilla Firefox, ESR'",
            record_argv("apt-cache")
        ),
    );
    let config = NativeBackendConfig {
        engine: fake.config(true),
    };
    backend_for(BackendId::Apt, &config).expect("apt adapter")
}

fn dpkg_listing(fake: &FakeBin) -> PathBuf {
    let path = fake.dir.path().join("dpkg-query.out");
    std::fs::write(
        &path,
        "bash\t5.2.15-2\tamd64\tinstalled\nzlib1g:amd64\t1.3\tamd64\tinstalled\nremoved\t1.0\tamd64\tconfig-files\n",
    )
    .expect("listing");
    path
}

/// Shell that records the program's argv, NUL-separated, in `<program>.argv`.
fn record_argv(program: &str) -> String {
    format!("printf '%s\\0' \"$@\" > \"$(dirname \"$0\")/{program}.argv\"\n")
}

/// A script body that records its argv and prints `message`.
fn log_and_echo(program: &str, message: &str) -> String {
    format!("{}echo '{message}'\n", record_argv(program))
}

#[tokio::test]
async fn install_runs_the_managers_own_argv_with_the_package_as_one_argument() {
    let fake = FakeBin::new();
    let backend = apt_with(&fake);
    let request = SystemRequest::new(
        vec!["firefox-esr".to_string(), "name with space".to_string()],
        Confirmation::Confirmed,
    );
    let outcome = backend.install(&request, &()).await.expect("install");
    assert!(outcome.applied);
    assert_eq!(outcome.installed, vec!["firefox-esr", "name with space"]);
    assert_eq!(
        fake.argv_of("apt-get"),
        vec![
            "install",
            "-y",
            "--no-install-recommends",
            "firefox-esr",
            "name with space"
        ]
    );
}

#[tokio::test]
async fn a_plan_never_runs_a_changing_command() {
    let fake = FakeBin::new();
    let backend = apt_with(&fake);
    let request = SystemRequest::new(vec!["firefox-esr".to_string()], Confirmation::PlanOnly);
    let outcome = backend.install(&request, &()).await.expect("plan");
    assert!(!outcome.applied);
    assert!(outcome.installed.is_empty());
    let argv = fake.argv_of("apt-get");
    assert!(argv.contains(&"--simulate".to_string()), "{argv:?}");
    assert!(
        !argv.contains(&"install".to_string()) || argv.first() == Some(&"--simulate".to_string())
    );
}

#[tokio::test]
async fn listing_reads_the_managers_output_and_drops_removed_packages() {
    let fake = FakeBin::new();
    let backend = apt_with(&fake);
    let packages = backend.list_installed().await.expect("list");
    assert_eq!(packages.len(), 2, "{packages:?}");
    assert_eq!(packages[0].name, "bash");
    assert_eq!(packages[0].version.as_deref(), Some("5.2.15-2"));
    assert_eq!(
        fake.argv_of("dpkg-query"),
        vec![
            "-W",
            "-f=${binary:Package}\t${Version}\t${Architecture}\t${db:Status-Status}\n"
        ]
    );
}

#[tokio::test]
async fn search_parses_the_managers_detached_search_command() {
    let fake = FakeBin::new();
    let backend = apt_with(&fake);
    let packages = backend.search("firefox").await.expect("search");
    assert_eq!(packages.len(), 1);
    assert_eq!(packages[0].name, "firefox-esr");
    assert_eq!(fake.argv_of("apt-cache"), vec!["search", "firefox"]);
}

#[tokio::test]
async fn a_failing_manager_exit_status_becomes_a_command_failure_with_stderr() {
    let fake = FakeBin::new();
    fake.install(
        "apt-get",
        "echo 'E: Unable to locate package nope' >&2; exit 100",
    )
    .install("dpkg", "exit 0")
    .install("dpkg-query", "exit 0")
    .install("apt-cache", "exit 0");
    let config = NativeBackendConfig {
        engine: fake.config(true),
    };
    let backend = backend_for(BackendId::Apt, &config).expect("apt adapter");
    let request = SystemRequest::new(vec!["nope".to_string()], Confirmation::Confirmed);
    let error = backend.install(&request, &()).await.unwrap_err();
    let message = error.to_string();
    assert!(message.contains("exit status 100"), "{message}");
    assert!(message.contains("Unable to locate package"), "{message}");
}

#[tokio::test]
async fn lock_contention_in_stderr_is_reported_as_busy_not_as_a_generic_failure() {
    let fake = FakeBin::new();
    fake.install(
        "apt-get",
        "echo 'E: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 42' >&2; exit 100",
    )
    .install("dpkg", "exit 0")
    .install("dpkg-query", "exit 0")
    .install("apt-cache", "exit 0");
    let config = NativeBackendConfig {
        engine: fake.config(true),
    };
    let backend = backend_for(BackendId::Apt, &config).expect("apt adapter");
    let request = SystemRequest::new(vec!["bash".to_string()], Confirmation::Confirmed);
    assert!(matches!(
        backend.install(&request, &()).await,
        Err(BackendError::Busy { .. })
    ));
}

#[tokio::test]
async fn apts_permanent_lock_files_do_not_stop_a_real_install() {
    // Debian keeps `/var/lib/dpkg/lock-frontend` on an idle machine and guards it with `flock`.
    // Reading its presence as a running operation made Nexa refuse every apt command — the live
    // apt job found it, and the symptom was an install reported as unconfirmed. The lock files are
    // written here exactly as debian:12 has them, and the install must go ahead.
    let fake = FakeBin::new();
    let config = fake.config(true);
    for name in ["/var/lib/dpkg/lock-frontend", "/var/lib/dpkg/lock"] {
        let lock = config.root.path(name);
        std::fs::create_dir_all(lock.parent().unwrap()).expect("lock dir");
        std::fs::write(&lock, "").expect("lock");
    }
    // "Installed by apt" is `apt-get` exit 0 *and* the package in the listing afterwards, so the
    // fakes have to answer both — the confirmation, not the spawn, is what the test is about.
    apt_with(&fake);
    let backend = ManagerBackend::new(
        nexa_backend_native::spec_for(BackendId::Apt).unwrap(),
        native_config_with(&fake, true),
    );
    let request = SystemRequest::new(vec!["bash".to_string()], Confirmation::Confirmed);
    backend.install(&request, &()).await.expect("install ran");
    // The manager really ran, and the lock files are untouched.
    assert!(fake.dir.path().join("apt-get.argv").exists());
    assert!(config.root.path("/var/lib/dpkg/lock-frontend").exists());
}

fn native_config_with(fake: &FakeBin, privileged: bool) -> EngineConfig {
    fake.config(privileged)
}

#[tokio::test]
async fn an_unprivileged_install_is_refused_before_the_manager_runs() {
    let fake = FakeBin::new();
    let backend = apt_with(&fake);
    // Rebuild with privilege withdrawn, over the same fakes.
    let backend = ManagerBackend::new(backend.spec(), native_config_with(&fake, false));
    let request = SystemRequest::new(vec!["bash".to_string()], Confirmation::Confirmed);
    let error = backend.install(&request, &()).await.unwrap_err();
    assert!(
        matches!(error, BackendError::MissingCapabilities { .. }),
        "{error}"
    );
    assert!(!fake.dir.path().join("apt-get.argv").exists());
}

#[tokio::test]
async fn a_manager_that_does_not_exist_is_reported_as_not_installed() {
    let fake = FakeBin::new();
    let mut config = fake.config(true);
    // No fake `pacman` was installed, and the search path holds only the empty fake directory.
    config.search_paths = vec![fake.dir.path().to_path_buf()];
    let backend = ManagerBackend::new(
        nexa_backend_native::spec_for(BackendId::Pacman).unwrap(),
        config,
    );
    let error = backend.detect().await.unwrap_err();
    assert!(
        matches!(error, BackendError::NotInstalled { .. }),
        "{error}"
    );
}

#[tokio::test]
async fn a_fake_pacman_proves_the_pacman_argv_is_the_documented_one() {
    let fake = FakeBin::new();
    fake.install("pacman", &log_and_echo("pacman", ""));
    let backend = ManagerBackend::new(
        nexa_backend_native::spec_for(BackendId::Pacman).unwrap(),
        native_config_with(&fake, true),
    );
    let request = SystemRequest::new(vec!["vim".to_string()], Confirmation::Confirmed);
    backend.install(&request, &()).await.expect("install");
    assert_eq!(fake.argv_of("pacman"), vec!["-S", "--noconfirm", "vim"]);
}

#[tokio::test]
async fn a_tool_that_hangs_is_killed_by_the_timeout() {
    let fake = FakeBin::new();
    fake.install("pacman", "sleep 30").install("dpkg", "exit 0");
    let mut config = native_config_with(&fake, true);
    config.timeout = std::time::Duration::from_millis(200);
    let backend = ManagerBackend::new(
        nexa_backend_native::spec_for(BackendId::Pacman).unwrap(),
        config,
    );
    let error = backend.list_installed().await.unwrap_err();
    assert!(matches!(error, BackendError::Timeout { .. }), "{error}");
}

/// The fakes must be real executables, not fixtures read from disk.
#[test]
fn the_fake_directory_really_holds_executables() {
    let fake = FakeBin::new();
    fake.install("apt-get", "exit 0");
    let path = fake.dir.path().join("apt-get");
    assert!(Path::new(&path).is_file());
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_ne!(mode & 0o111, 0, "the fake is not executable");
}
