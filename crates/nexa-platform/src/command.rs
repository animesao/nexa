//! Running a probe command, with no shell.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Minimal result of running a probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    /// Standard output, trimmed.
    pub stdout: String,
    /// Exit code, or `-1` when terminated by a signal.
    pub status: i32,
}

impl Probe {
    /// Whether the command exited successfully.
    #[must_use]
    pub fn ok(&self) -> bool {
        self.status == 0
    }

    /// Resolve a program on `PATH` without running it.
    #[must_use]
    pub fn which(program: &str) -> Option<PathBuf> {
        lookup(program)
    }

    /// Resolve a program in explicit directories first, then on `PATH`.
    ///
    /// The explicit directories exist so a caller can point at a directory it controls (a test's
    /// fake managers, or a manager installed under a non-standard prefix) without mutating the
    /// process environment, which is global, racy between tests, and unsafe in the 2024 edition.
    #[must_use]
    pub fn which_in(directories: &[PathBuf], program: &str) -> Option<PathBuf> {
        for directory in directories {
            let candidate = directory.join(program);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
        lookup(program)
    }

    /// Run `program --version` and return the first version-looking token, if it answered.
    ///
    /// Returns `None` rather than an error: a tool that does not understand `--version`, or that
    /// prints prose, is a tool whose version Nexa does not know, not a broken machine.
    #[must_use]
    pub fn version_of(program: &str) -> Option<String> {
        Self::version_of_in(&[], program)
    }

    /// [`Probe::version_of`], resolving the program in `directories` first.
    #[must_use]
    pub fn version_of_in(directories: &[PathBuf], program: &str) -> Option<String> {
        let path = Self::which_in(directories, program)?;
        let probe = run(&path, &["--version"])?;
        if !probe.ok() {
            return None;
        }
        crate::discover::version_from_output(probe.stdout.lines().next().unwrap_or_default())
    }
}

/// Run `program` with structured arguments, returning `None` when it cannot be spawned.
///
/// Deliberately not `Result`: a missing probe binary is an expected outcome on a machine that
/// does not have the software, not an error to be propagated.
///
/// `ETXTBSY` is retried a few times. The kernel returns it while another process
/// holds the program open for writing — which is what a package manager upgrading itself looks
/// like — and treating that transient state as "present but could not be executed" reports a
/// working manager as unavailable. The window is milliseconds; five attempts with a growing pause
/// covers it without turning a genuinely broken binary into a slow success.
#[must_use]
pub fn run(program: &Path, args: &[&str]) -> Option<Probe> {
    // Linux's `ETXTBSY`, as `raw_os_error` reports it.
    const ETXTBSY: i32 = 26;
    // Bounded, and short: past a few tens of milliseconds the file is being written by something
    // the caller needs to hear about.
    const PROBE_ATTEMPTS: u32 = 5;
    let mut attempt = 0;
    loop {
        attempt += 1;
        let outcome = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("LC_ALL", "C")
            .env("LANG", "C")
            .output();
        match outcome {
            Ok(output) => {
                return Some(Probe {
                    stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
                    status: output.status.code().unwrap_or(-1),
                });
            }
            Err(error) if error.raw_os_error() == Some(ETXTBSY) && attempt < PROBE_ATTEMPTS => {
                std::thread::sleep(std::time::Duration::from_millis(20 * u64::from(attempt)));
            }
            Err(_) => return None,
        }
    }
}

/// First line of a command's output, when it ran and printed something.
#[must_use]
pub fn first_line(program: &Path, args: &[&str]) -> Option<String> {
    let probe = run(program, args)?;
    if !probe.ok() {
        return None;
    }
    probe
        .stdout
        .lines()
        .next()
        .map(|line| line.trim().to_string())
}

/// A `PATH` lookup that does not execute anything, for reporting only.
#[must_use]
pub fn lookup(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    // A binary on PATH is a fact; whether two directories contain the same name is a question
    // for the discovery layer, which keeps every hit rather than the first.
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

/// Whether `path` is a regular file with an execute bit set.
#[must_use]
pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}
