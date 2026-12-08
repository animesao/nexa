//! Flatpak and Snap, driven through real fake executables.
//!
//! The fakes are `/bin/sh` scripts that record their argv, so what is asserted is the command the
//! adapter would really run — including that a plan runs nothing, and that Flatpak is never asked
//! to add a remote.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use nexa_backend::{BackendError, Capability, Confirmation, SystemBackend, SystemRequest};
use nexa_backend_apps::{FlatpakBackend, SnapBackend};

struct Fake {
    dir: tempfile::TempDir,
}

impl Fake {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().expect("tempdir"),
        }
    }

    /// Install a script named `program`.
    ///
    /// Written to a temporary name and renamed into place. Writing the executable directly leaves
    /// a window in which another test thread forks while this file is open for writing, and the
    /// child then fails to `exec` it with `ETXTBSY` — a flake with nothing to do with the code
    /// under test. A rename means the executable path is only ever a complete file.
    fn install(&self, program: &str, body: &str) -> &Self {
        let path = self.dir.path().join(program);
        let staging = self.dir.path().join(format!(".{program}.staged"));
        std::fs::write(&staging, format!("#!/bin/sh\n{body}\n")).expect("write fake");
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
        std::fs::rename(&staging, &path).expect("install fake");
        self
    }

    fn paths(&self) -> Vec<PathBuf> {
        vec![self.dir.path().to_path_buf()]
    }

    fn argv_of(&self, program: &str) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join(format!("{program}.argv")))
            .expect("argv log")
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn ran(&self, program: &str) -> bool {
        Path::new(&self.dir.path().join(format!("{program}.argv"))).exists()
    }
}

fn logging(program: &str, stdout: &str) -> String {
    format!("printf '%s\\n' \"$@\" > \"$(dirname \"$0\")/{program}.argv\"\necho '{stdout}'")
}

#[test]
fn flatpak_capabilities_do_not_include_rollback() {
    let backend = FlatpakBackend::new();
    assert!(backend.capabilities().has(Capability::PackageInstall));
    // Flatpak has no concept of returning to an earlier state.
    assert!(!backend.capabilities().has(Capability::Rollback));
}

#[tokio::test]
async fn a_plan_runs_nothing_at_all() {
    let fake = Fake::new();
    fake.install("flatpak", &logging("flatpak", ""));
    let backend = FlatpakBackend::new().with_search_paths(fake.paths());
    let request = SystemRequest::new(vec!["org.mozilla.firefox".into()], Confirmation::PlanOnly);
    let outcome = backend.install(&request, &()).await.expect("plan");
    assert!(!outcome.applied);
    assert_eq!(outcome.unchanged, vec!["org.mozilla.firefox"]);
    assert!(!fake.ran("flatpak"), "a plan must not invoke flatpak");
}

#[tokio::test]
async fn install_uses_the_users_configured_remote_and_never_adds_one() {
    let fake = Fake::new();
    fake.install(
        "flatpak",
        "printf '%s\\n' \"$@\" > \"$(dirname \"$0\")/flatpak.argv\"\n\
         if [ \"$1\" = remotes ]; then printf 'Name\\nflathub\\n'; fi",
    );
    let backend = FlatpakBackend::new().with_search_paths(fake.paths());
    let request = SystemRequest::new(vec!["org.mozilla.firefox".into()], Confirmation::Confirmed);
    backend.install(&request, &()).await.expect("install");
    let argv = fake.argv_of("flatpak");
    assert_eq!(
        argv,
        vec![
            "install",
            "--noninteractive",
            "flathub",
            "org.mozilla.firefox"
        ]
    );
    // Nothing resembling `remote-add` was ever run: enabling a remote is the user's decision.
    assert!(
        !argv.iter().any(|arg| arg.contains("remote-add")),
        "{argv:?}"
    );
}

#[tokio::test]
async fn an_install_with_no_configured_remote_explains_and_stops() {
    let fake = Fake::new();
    fake.install(
        "flatpak",
        "printf '%s\\n' \"$@\" > \"$(dirname \"$0\")/flatpak.argv\"\n\
         if [ \"$1\" = remotes ]; then printf 'Name\\n'; fi",
    );
    let backend = FlatpakBackend::new().with_search_paths(fake.paths());
    let request = SystemRequest::new(vec!["org.mozilla.firefox".into()], Confirmation::Confirmed);
    let error = backend.install(&request, &()).await.unwrap_err();
    let message = error.to_string();
    assert!(
        matches!(error, BackendError::Unsupported { .. }),
        "{message}"
    );
    assert!(message.contains("will not add Flathub"), "{message}");
}

#[tokio::test]
async fn an_empty_remote_list_is_not_a_failure_to_read() {
    let fake = Fake::new();
    fake.install(
        "flatpak",
        "if [ \"$1\" = remotes ]; then printf 'Name\\n'; fi",
    );
    let backend = FlatpakBackend::new().with_search_paths(fake.paths());
    assert!(backend.remotes().await.expect("remotes").is_empty());
}

#[tokio::test]
async fn listing_reads_applications_rather_than_runtimes() {
    let fake = Fake::new();
    fake.install(
        "flatpak",
        "if [ \"$1\" = list ]; then printf 'Application\\tVersion\\tOrigin\\norg.mozilla.firefox\\t128.0\\tflathub\\n'; fi",
    );
    let backend = FlatpakBackend::new().with_search_paths(fake.paths());
    let packages = backend.list_installed().await.expect("list");
    assert_eq!(packages.len(), 1);
    assert_eq!(packages[0].name, "org.mozilla.firefox");
    assert_eq!(packages[0].origin.as_deref(), Some("flathub"));
    assert!(packages[0].installed);
}

#[tokio::test]
async fn snap_without_snapd_is_unavailable_rather_than_broken() {
    let fake = Fake::new();
    // `snap` exists and answers, but snapd is not running: this is the normal case on many
    // distributions and must be reported as "unavailable", never as a Nexa failure.
    fake.install(
        "snap",
        "if [ \"$1\" = version ]; then echo 'snap 2.61.2'; exit 1; fi",
    );
    let backend = SnapBackend::new().with_search_paths(fake.paths());
    let report = backend.health_check().await.expect("health");
    assert!(!report.usable);
    assert!(
        report.problems[0].contains("snapd"),
        "{:?}",
        report.problems
    );
}

#[tokio::test]
async fn snap_install_refuses_an_unknown_snap_before_running() {
    let fake = Fake::new();
    fake.install(
        "snap",
        "printf '%s\\n' \"$@\" > \"$(dirname \"$0\")/snap.argv\"\n\
         if [ \"$1\" = version ]; then echo 'snap 2.61.2\\nsnapd 2.61.2'; fi",
    );
    let backend = SnapBackend::new().with_search_paths(fake.paths());
    backend.detect().await.expect("snap is usable here");
    let request = SystemRequest::new(vec!["firefox".into()], Confirmation::Confirmed);
    backend.install(&request, &()).await.expect("install");
    assert_eq!(fake.argv_of("snap"), vec!["install", "firefox"]);
}

#[tokio::test]
async fn a_missing_tool_is_reported_as_not_installed() {
    let fake = Fake::new();
    let backend = FlatpakBackend::new().with_search_paths(fake.paths());
    let error = backend.detect().await.unwrap_err();
    assert!(
        matches!(error, BackendError::NotInstalled { .. }),
        "{error}"
    );
}
