//! Running a package manager safely.
//!
//! Everything a distribution backend does goes through [`Engine`], which is why the safety
//! properties are stated once rather than per adapter:
//!
//! - arguments are `Vec<String>`, never a shell string (there is no `sh -c` anywhere in this crate);
//! - a lock file that exists is reported as [`BackendError::Busy`] *before* the manager is run, so
//!   Nexa never deletes or bypasses it;
//! - changing operations are refused without [`Confirmation::Confirmed`] and without privilege;
//! - `PlanOnly` maps to the manager's own dry-run flag, and to an explicit refusal when it has none.

use std::path::{Path, PathBuf};
use std::time::Duration;

use nexa_backend::model::{ProgressEvent, ProgressSink};
use nexa_backend::{BackendError, Confirmation, SystemOutcome, SystemRequest};
use nexa_platform::BackendId;

use crate::journal::Journal;
use crate::manager::{Command, ManagerSpec};

/// Where a manager's lock files live, re-rooted so tests never inspect the host.
#[derive(Debug, Clone)]
pub struct Root {
    prefix: PathBuf,
}

impl Root {
    /// The host root.
    #[must_use]
    pub fn host() -> Self {
        Self {
            prefix: PathBuf::from("/"),
        }
    }

    /// A re-rooted filesystem, for tests.
    #[must_use]
    pub fn at(prefix: impl Into<PathBuf>) -> Self {
        Self {
            prefix: prefix.into(),
        }
    }

    /// Translate an absolute host path into this root.
    ///
    /// A relative path is joined as-is; nothing escapes the prefix, and nothing is normalised into
    /// a parent directory, because the only inputs are the literals in [`ManagerSpec::locks`].
    #[must_use]
    pub fn path(&self, absolute: &str) -> PathBuf {
        if self.prefix == Path::new("/") {
            PathBuf::from(absolute)
        } else {
            self.prefix.join(absolute.trim_start_matches('/'))
        }
    }
}

/// Configuration of one adapter.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Ask the manager not to prompt, through its environment where a flag is not enough.
    pub non_interactive: bool,
    /// Per-command timeout. Package installs are slow; the default is generous.
    pub timeout: Duration,
    /// Filesystem root the lock checks use.
    pub root: Root,
    /// Whether the process may perform privileged operations.
    pub privileged: bool,
    /// Directories searched for a manager's programs *before* `PATH`.
    ///
    /// Empty on a real machine. Tests point this at a directory of fakes, which is also the only
    /// way to put a manager under a non-standard prefix without mutating the process environment.
    pub search_paths: Vec<PathBuf>,
    /// Where to note a change before running it, so an interrupted run is discoverable.
    ///
    /// `None` disables journalling entirely, which is what a read-only caller wants. Writing the
    /// note can never fail a change: see [`Journal`].
    ///
    /// (`Journal` is re-exported at the crate root; the module it lives in is private, which is why
    /// this links to the type and not to `crate::journal`.)
    pub journal: Option<Journal>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            non_interactive: true,
            timeout: Duration::from_secs(30 * 60),
            root: Root::host(),
            privileged: false,
            search_paths: Vec::new(),
            journal: None,
        }
    }
}

/// Executes one manager's commands.
#[derive(Debug, Clone)]
pub struct Engine {
    spec: &'static ManagerSpec,
    config: EngineConfig,
}

impl Engine {
    /// Build an engine for a manager spec.
    #[must_use]
    pub fn new(spec: &'static ManagerSpec, config: EngineConfig) -> Self {
        Self { spec, config }
    }

    /// The spec being driven.
    #[must_use]
    pub fn spec(&self) -> &'static ManagerSpec {
        self.spec
    }

    /// Which backend this is.
    #[must_use]
    pub fn backend(&self) -> BackendId {
        self.spec.id
    }

    /// Whether the process may make privileged changes.
    #[must_use]
    pub fn privileged(&self) -> bool {
        self.config.privileged
    }

    /// Resolve one of the manager's programs, honouring [`EngineConfig::search_paths`].
    #[must_use]
    pub fn which(&self, program: &str) -> Option<PathBuf> {
        nexa_platform::Probe::which_in(&self.config.search_paths, program)
    }

    /// The resolved path of a program, or its bare name when it was not found.
    ///
    /// Spawning by absolute path is what lets a test drive a fake at all; on a real machine the
    /// resolved path is the same one `PATH` would produce.
    fn executable(&self, program: &str) -> String {
        self.which(program).map_or_else(
            || program.to_string(),
            |path| path.to_string_lossy().into_owned(),
        )
    }

    /// The version of one of the manager's programs, honouring the search path.
    #[must_use]
    pub fn version_of(&self, program: &str) -> Option<String> {
        nexa_platform::Probe::version_of_in(&self.config.search_paths, program)
    }

    /// Whether a lock file that means "another manager is running" is present.
    ///
    /// This does *not* take the lock, delete it, or wait on it. It reports, so Nexa can refuse with
    /// an explanation instead of letting the manager fail confusingly.
    ///
    /// Only managers whose lock exists *while they run* are checked here. apt has no entry: dpkg
    /// keeps its lock files forever, so presence said nothing, and Nexa refused every apt command
    /// as "busy" on an idle machine (found by the live apt job). apt is asked a different way — its
    /// own stderr, which says "Could not get lock" — and that is a fact about the run rather than
    /// an inference from a file.
    #[must_use]
    pub fn lock_holder(&self) -> Option<PathBuf> {
        self.spec
            .locks
            .iter()
            .map(|lock| self.config.root.path(lock))
            .find(|path| path.exists())
    }

    /// Refuse when the manager is busy.
    ///
    /// # Errors
    /// [`BackendError::Busy`] naming the lock file, because "wait for the other apt to finish" is
    /// the only correct action.
    pub fn ensure_unlocked(&self) -> Result<(), BackendError> {
        match self.lock_holder() {
            Some(lock) => Err(BackendError::Busy {
                backend: self.spec.id.as_str(),
                detail: format!(
                    "{} exists, so another package operation is running; Nexa does not remove or \
                     bypass package-manager locks",
                    lock.display()
                ),
            }),
            None => Ok(()),
        }
    }

    /// Refuse a changing operation that needs root when the process is not privileged.
    ///
    /// # Errors
    /// [`BackendError::PermissionDenied`], with what to run instead.
    pub fn ensure_privileged(&self, operation: &'static str) -> Result<(), BackendError> {
        if self.spec.needs_root && !self.config.privileged {
            return Err(BackendError::PermissionDenied {
                operation,
                detail: format!(
                    "`{}` needs root; re-run with sudo, or let an administrator run it",
                    self.spec.program
                ),
            });
        }
        Ok(())
    }

    /// Run a command, returning its stdout.
    ///
    /// `plan` selects the manager's dry-run flags; when the manager has none, a `plan` request is
    /// refused rather than executed.
    ///
    /// # Errors
    /// - [`BackendError::Busy`] when a lock is present.
    /// - [`BackendError::Unsupported`] when a plan was asked for and the manager cannot plan.
    /// - [`BackendError::CommandFailed`] on a non-zero exit, with the tail of stderr.
    /// - [`BackendError::Timeout`] when the command outlives the budget.
    pub async fn run(
        &self,
        command: Command,
        tail: &[String],
        plan: bool,
    ) -> Result<String, BackendError> {
        self.ensure_unlocked()?;
        let argv = self.argv_for(command, tail, plan)?;
        self.spawn(&argv).await
    }

    /// Run a *reading* command, which a lock must never block.
    ///
    /// A listing, a search and an info query change nothing and take no lock of their own; each
    /// works while another manager runs. The pre-flight check exists so Nexa does not queue a
    /// change behind somebody else's, and applying it to a read turned a momentary lock — or
    /// dpkg's permanent lock files — into "unknown" for the confirmation step, which is exactly
    /// when Nexa most needs to look: it asks the manager what it has *immediately after* a change.
    ///
    /// # Errors
    /// As [`Self::run`], without the lock refusal.
    pub async fn run_read(
        &self,
        command: Command,
        tail: &[String],
    ) -> Result<String, BackendError> {
        let argv = self.argv_for(command, tail, false)?;
        self.spawn(&argv).await
    }

    /// Run a changing command, noting it in the journal while it runs.
    ///
    /// The note is written before the manager starts and removed when it exits, whatever the exit
    /// status: a failed change is not an interrupted one. Only the absence of a note distinguishes
    /// "the process died here" from "the manager said no", and that distinction cannot be recovered
    /// afterwards, which is why it is recorded now.
    ///
    /// # Errors
    /// Whatever [`Engine::run`] returns.
    pub async fn run_journaled(
        &self,
        command: Command,
        packages: &[String],
        plan: bool,
    ) -> Result<String, BackendError> {
        let Some(journal) = &self.config.journal else {
            return self.run(command, packages, plan).await;
        };
        // A plan changes nothing, so it has nothing to recover from and would only make `nexa
        // doctor` noisier.
        if plan {
            return self.run(command, packages, plan).await;
        }
        let argv = self.argv_for(command, packages, plan)?;
        let id = journal.begin(
            self.spec.id,
            &argv.first().cloned().unwrap_or_default(),
            argv.get(1..).unwrap_or_default(),
            packages,
            plan,
        );
        let outcome = self.spawn(&argv).await;
        if let Some(id) = id {
            journal.finish(&id);
        }
        outcome
    }

    /// The exact argv a command would run. Separated from execution so the plan path is testable
    /// without pretending to run a real package manager.
    ///
    /// # Errors
    /// [`BackendError::Unsupported`] when `plan` was asked for and the manager has no simulation
    /// mode.
    pub fn argv_for(
        &self,
        command: Command,
        tail: &[String],
        plan: bool,
    ) -> Result<Vec<String>, BackendError> {
        let mut argv = command.argv(tail);
        if plan {
            let dry = self.spec.dry_run.ok_or(BackendError::Unsupported {
                backend: self.spec.id.as_str(),
                operation: "dry run: this package manager has no simulation mode",
            })?;
            // Dry-run flags go after the program and before the package names, which is where every
            // manager in this crate accepts them.
            let after_program = argv.split_off(1);
            argv.extend(dry.iter().map(|flag| (*flag).to_string()));
            argv.extend(after_program);
        }
        Ok(argv)
    }

    /// Spawn, retrying briefly when the kernel says the executable is still being written.
    ///
    /// `ETXTBSY` (`Text file busy`, errno 26) means some process holds the file open for writing.
    /// For a package manager that is a real condition — a manager upgrades its own helper
    /// programs — and for a program that was installed a moment ago it is a transient state that
    /// clears by itself. It is never worth retrying more than a few tens of milliseconds: past
    /// that, the file is being written by something the caller needs to know about, and the error
    /// is the honest answer.
    async fn spawn_retrying(
        &self,
        mut command: tokio::process::Command,
        program: &str,
        executable: &str,
    ) -> Result<tokio::process::Child, BackendError> {
        // Linux's `ETXTBSY`.
        const ETXTBSY: i32 = 26;
        const ATTEMPTS: u32 = 5;
        let mut attempt = 0;
        loop {
            attempt += 1;
            match command.spawn() {
                Ok(child) => return Ok(child),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(BackendError::NotInstalled {
                        binary: program.to_string(),
                        hint: format!("install `{program}` or select another backend"),
                    });
                }
                Err(error) if error.raw_os_error() == Some(ETXTBSY) && attempt < ATTEMPTS => {
                    tracing::debug!(program, attempt, "executable is still being written");
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(error) => {
                    return Err(BackendError::io(PathBuf::from(executable), error));
                }
            }
        }
    }

    async fn spawn(&self, argv: &[String]) -> Result<String, BackendError> {
        let Some((program, args)) = argv.split_first() else {
            return Err(BackendError::Inconsistent(
                "an empty argv cannot be run".to_string(),
            ));
        };
        let executable = self.executable(program);
        let mut command = tokio::process::Command::new(&executable);
        command.args(args);
        command.stdin(std::process::Stdio::null());
        command.stdout(std::process::Stdio::piped());
        command.stderr(std::process::Stdio::piped());
        command.env("LC_ALL", "C");
        command.env("LANG", "C");
        if self.config.non_interactive {
            // Each manager asks its questions differently; these are the three variables that stop
            // a prompt from waiting on a terminal that is not there.
            command.env("DEBIAN_FRONTEND", "noninteractive");
        }
        let child = self.spawn_retrying(command, program, &executable).await?;
        let output = tokio::time::timeout(self.config.timeout, child.wait_with_output())
            .await
            .map_err(|_| BackendError::Timeout {
                program: program.clone(),
                timeout: self.config.timeout,
            })?
            .map_err(|error| BackendError::io(PathBuf::from(&executable), error))?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if output.status.success() {
            return Ok(stdout);
        }
        // A lock contention the manager itself discovered is still "busy", not a generic failure:
        // the user's next step is the same either way. For a manager that keeps its lock files
        // forever (`spec.lock_in_stderr`) this is not a fallback, it is the only mechanism — and
        // it reports what happened rather than what a file's existence suggested.
        if is_lock_contention(&stderr) {
            return Err(BackendError::Busy {
                backend: self.spec.id.as_str(),
                detail: tail(&stderr, 2000),
            });
        }
        Err(BackendError::CommandFailed {
            program: program.clone(),
            args: args.to_vec(),
            code: output.status.code().unwrap_or(-1),
            stderr: tail(&stderr, 2000),
        })
    }

    /// A changing operation with the confirmation rules applied.
    ///
    /// # Errors
    /// Whatever [`Engine::run`] or [`Engine::ensure_privileged`] would return.
    pub async fn change(
        &self,
        request: &SystemRequest,
        command: Command,
        sink: &dyn ProgressSink,
    ) -> Result<SystemOutcome, BackendError> {
        if request.packages.is_empty() {
            // An empty list means "everything" only for upgrade, which calls `run` directly.
            return Err(BackendError::Inconsistent(
                "a change request needs at least one package".to_string(),
            ));
        }
        if request.confirmation.is_confirmed() {
            self.ensure_privileged("a package change")?;
        }
        sink.emit(ProgressEvent::Stage {
            key: "package-manager",
            message: format!(
                "{} {} ({})",
                command.program,
                command.args.join(" "),
                request.packages.join(" ")
            ),
        });
        let plan = request.confirmation == Confirmation::PlanOnly;
        self.run_journaled(command, &request.packages, plan).await?;
        sink.emit(ProgressEvent::StageDone {
            key: "package-manager",
        });
        Ok(SystemOutcome {
            applied: request.confirmation.is_confirmed(),
            ..SystemOutcome::empty()
        })
    }
}

fn tail(text: &str, limit: usize) -> String {
    let trimmed = text.trim();
    if trimmed.len() <= limit {
        return trimmed.to_string();
    }
    let start = trimmed.len() - limit;
    let start = trimmed
        .char_indices()
        .map(|(index, _)| index)
        .find(|index| *index >= start)
        .unwrap_or(0);
    format!("…{}", trimmed.get(start..).unwrap_or_default().trim())
}

/// Whether a manager's stderr says another operation holds the lock.
#[must_use]
pub fn is_lock_contention(stderr: &str) -> bool {
    let lowered = stderr.to_lowercase();
    [
        "could not get lock",
        "unable to acquire the dpkg frontend lock",
        "is another process using it",
        "unable to lock database",
        "could not lock database",
        "failed to init transaction",
        "the database is locked",
        "waiting for another instance",
        "locked by another process",
        "system is busy",
        "another application is using",
    ]
    .iter()
    .any(|needle| lowered.contains(needle))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::manager::{APT, PACMAN, XBPS};

    fn engine(spec: &'static ManagerSpec, root: &Path, privileged: bool) -> Engine {
        Engine::new(
            spec,
            EngineConfig {
                root: Root::at(root),
                privileged,
                ..EngineConfig::default()
            },
        )
    }

    #[test]
    fn an_existing_lock_is_reported_as_busy_and_never_removed() {
        // pacman creates `db.lck` only while it runs, so presence is the signal for it.
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("var/lib/pacman/db.lck");
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        std::fs::write(&lock, "").unwrap();

        let engine = engine(&PACMAN, dir.path(), true);
        let error = engine.ensure_unlocked().unwrap_err();
        assert!(matches!(error, BackendError::Busy { .. }));
        assert!(
            error.to_string().contains("does not remove or bypass"),
            "{error}"
        );
        // And the lock is still there: reporting is not touching.
        assert!(lock.exists());
    }

    #[test]
    fn no_lock_means_clear() {
        let dir = tempfile::tempdir().unwrap();
        assert!(engine(&PACMAN, dir.path(), true).ensure_unlocked().is_ok());
    }

    #[test]
    fn apts_permanent_lock_files_are_not_treated_as_contention() {
        // Debian keeps both of these on an idle machine and guards them with `flock`. Reading
        // their presence as a running operation made Nexa refuse every apt command on a machine
        // where nothing was running — the live apt job caught it, and the failure looked like a
        // broken install. apt reports contention on stderr instead, which `spawn` reads.
        let dir = tempfile::tempdir().unwrap();
        for name in ["var/lib/dpkg/lock-frontend", "var/lib/dpkg/lock"] {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
        }
        let engine = engine(&APT, dir.path(), true);
        assert!(
            engine.ensure_unlocked().is_ok(),
            "an idle dpkg was reported as a running operation"
        );
        // And nothing was removed: asking is not touching.
        assert!(dir.path().join("var/lib/dpkg/lock-frontend").exists());
        // The manager's own word is what settles it.
        assert!(is_lock_contention(
            "E: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 1234 (apt-get)"
        ));
    }

    #[test]
    fn a_reading_command_takes_a_different_path_from_a_change() {
        // `run_read` is what the confirmation step uses: a listing must never be refused by a
        // lock, because it is how Nexa finds out what actually happened. That the two paths
        // differ is the contract; the fake-manager tests exercise both end to end.
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("var/lib/pacman/db.lck");
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        std::fs::write(&lock, "").unwrap();
        let engine = engine(&PACMAN, dir.path(), true);
        assert!(engine.ensure_unlocked().is_err());
        // The read path builds the same argv and does not consult the lock at all.
        assert!(engine.argv_for(PACMAN.list_installed, &[], false).is_ok());
    }

    #[test]
    fn a_changing_operation_without_root_is_refused_before_running_anything() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(&PACMAN, dir.path(), false);
        let error = engine.ensure_privileged("install").unwrap_err();
        assert!(matches!(error, BackendError::PermissionDenied { .. }));
        assert!(error.to_string().contains("needs root"), "{error}");
    }

    #[test]
    fn argv_is_a_vector_and_never_a_shell_string() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(&APT, dir.path(), true);
        let argv = APT.install.argv(&["firefox-esr".to_string()]);
        assert_eq!(
            argv,
            vec![
                "apt-get",
                "install",
                "-y",
                "--no-install-recommends",
                "firefox-esr"
            ]
        );
        // A package name that contains shell metacharacters stays exactly one argv element.
        let argv = APT.install.argv(&["weird;rm -rf /".to_string()]);
        assert_eq!(argv.len(), 5);
        assert_eq!(argv.last().map(String::as_str), Some("weird;rm -rf /"));
        assert!(engine.privileged());
    }

    #[test]
    fn the_specs_primary_program_is_the_one_that_runs() {
        for spec in crate::manager::ALL {
            assert_eq!(spec.install.program, spec.program, "{}", spec.id);
        }
    }

    #[test]
    fn lock_contention_is_recognised_across_managers() {
        for text in [
            "E: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 1",
            "error: failed to init transaction (unable to lock database)",
            "error: could not lock database: File exists",
            "Unable to acquire the dpkg frontend lock",
            "zypper: waiting for another instance to finish",
            "error: [/var/lib/pacman/db.lck] locked by another process",
        ] {
            assert!(is_lock_contention(text), "{text}");
        }
        assert!(!is_lock_contention("E: Unable to locate package nope"));
    }

    #[test]
    fn a_plan_puts_the_dry_run_flags_before_the_package_names() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(&APT, dir.path(), true);
        let argv = engine
            .argv_for(APT.install, &["firefox-esr".to_string()], true)
            .unwrap();
        assert_eq!(
            argv,
            vec![
                "apt-get",
                "--simulate",
                "--quiet",
                "--no-download",
                "install",
                "-y",
                "--no-install-recommends",
                "firefox-esr",
            ]
        );
        // Without the plan flag, nothing is added.
        let argv = engine
            .argv_for(APT.install, &["firefox-esr".to_string()], false)
            .unwrap();
        assert!(!argv.iter().any(|arg| arg == "--simulate"));
    }

    #[test]
    fn a_plan_for_xbps_is_refused_because_it_has_no_simulation_mode() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(&XBPS, dir.path(), true);
        let error = engine
            .argv_for(XBPS.install, &["vim".to_string()], true)
            .unwrap_err();
        assert!(matches!(error, BackendError::Unsupported { .. }), "{error}");
        assert!(error.to_string().contains("no simulation mode"), "{error}");
    }

    #[test]
    fn root_rebasing_never_escapes_the_prefix() {
        let root = Root::at("/tmp/x");
        assert_eq!(
            root.path("/var/lib/dpkg"),
            PathBuf::from("/tmp/x/var/lib/dpkg")
        );
        assert_eq!(root.path(""), PathBuf::from("/tmp/x"));
        let host = Root::host();
        assert_eq!(host.path("/var/lib/dpkg"), PathBuf::from("/var/lib/dpkg"));
    }

    #[test]
    fn a_stderr_tail_is_cut_on_a_character_boundary() {
        let long = format!("{}é", "x".repeat(1998));
        let cut = tail(&long, 10);
        assert!(cut.starts_with('…'), "{cut}");
        assert!(cut.chars().count() <= 11);
    }
}
