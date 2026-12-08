//! Running an application-management tool, without a shell.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use nexa_backend::BackendError;
use nexa_platform::Probe;

/// One executable.
#[derive(Debug, Clone)]
pub struct Tool {
    program: String,
    timeout: Duration,
    /// Extra directories searched before `PATH`, for tests and non-standard prefixes.
    search_paths: Vec<PathBuf>,
}

impl Tool {
    /// Build for a program name.
    #[must_use]
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            timeout: Duration::from_secs(30 * 60),
            search_paths: Vec::new(),
        }
    }

    /// Search these directories for the program before `PATH`.
    #[must_use]
    pub fn with_search_paths(mut self, directories: Vec<PathBuf>) -> Self {
        self.search_paths = directories;
        self
    }

    /// The program name, for messages.
    #[must_use]
    pub fn program(&self) -> &str {
        &self.program
    }

    /// Override the timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Resolve and probe the tool.
    ///
    /// # Errors
    /// [`BackendError::NotInstalled`] when the program is not on `PATH`.
    pub fn detect(&self) -> Result<(), BackendError> {
        if Probe::which_in(&self.search_paths, &self.program).is_some() {
            Ok(())
        } else {
            Err(BackendError::NotInstalled {
                binary: self.program.clone(),
                hint: "install it, or Nexa will use another backend for this package".to_string(),
            })
        }
    }

    /// The tool's version, when it answers.
    #[must_use]
    pub fn version(&self) -> Option<String> {
        Probe::version_of_in(&self.search_paths, &self.program)
    }

    /// Run with owned arguments and return stdout.
    ///
    /// Arguments are a vector, so a package name is always exactly one `argv` element. There is no
    /// shell anywhere in this path.
    ///
    /// # Errors
    /// - [`BackendError::NotInstalled`] if the program cannot be spawned.
    /// - [`BackendError::Timeout`] if it outlives the budget.
    /// - [`BackendError::CommandFailed`] with the stderr tail on a non-zero exit.
    pub async fn run(&self, args: &[String]) -> Result<String, BackendError> {
        let executable = Probe::which_in(&self.search_paths, &self.program).map_or_else(
            || self.program.clone(),
            |path| path.to_string_lossy().into_owned(),
        );
        let mut command = tokio::process::Command::new(&executable);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("LC_ALL", "C")
            .env("LANG", "C");
        let child = retry_busy(command, &self.program).await?;
        let output = tokio::time::timeout(self.timeout, child.wait_with_output())
            .await
            .map_err(|_| BackendError::Timeout {
                program: self.program.clone(),
                timeout: self.timeout,
            })?
            .map_err(|error| BackendError::io(PathBuf::from(&self.program), error))?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if output.status.success() {
            return Ok(stdout);
        }
        Err(BackendError::CommandFailed {
            program: self.program.clone(),
            args: args.to_vec(),
            code: output.status.code().unwrap_or(-1),
            stderr: tail(&stderr, 2000),
        })
    }

    /// Convenience for the borrowed form used by the adapters.
    ///
    /// # Errors
    /// Whatever [`Tool::run`] returns.
    pub async fn args(&self, args: &[&str]) -> Result<String, BackendError> {
        let owned: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
        self.run(&owned).await
    }
}

/// Spawn, retrying the one error that means "the file is being written right now".
///
/// Linux returns `ETXTBSY` when a process holds a write handle on the executable at the moment it
/// is executed. That is a transient state, not a broken installation: it happens while a manager is
/// being upgraded, and it happens in a test process whose other threads are writing the next fake
/// while this one forks. Treating it as a backend failure would report a working tool as missing.
///
/// # Errors
/// [`BackendError::NotInstalled`] when the program does not exist, and the I/O error otherwise,
/// after a bounded number of attempts.
async fn retry_busy(
    mut command: tokio::process::Command,
    program: &str,
) -> Result<tokio::process::Child, BackendError> {
    // Linux's `ETXTBSY`, as `raw_os_error` reports it.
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
                    hint: "install it to use this backend".to_string(),
                });
            }
            Err(error) if error.raw_os_error() == Some(ETXTBSY) && attempt < ATTEMPTS => {
                tracing::debug!(program, attempt, "executable is still being written");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Err(error) => return Err(BackendError::io(PathBuf::from(program), error)),
        }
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    fn script(dir: &std::path::Path, body: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join("tool");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[tokio::test]
    async fn arguments_reach_the_program_unsplit() {
        let dir = tempfile::tempdir().unwrap();
        let path = script(
            &dir.path().join("bin"),
            "for a in \"$@\"; do echo \"[$a]\"; done",
        );
        let tool = Tool::new(path.to_string_lossy().to_string());
        let output = tool
            .run(&[
                "install".to_string(),
                "name with space".to_string(),
                "semi;colon".to_string(),
            ])
            .await
            .unwrap();
        assert_eq!(output, "[install]\n[name with space]\n[semi;colon]\n");
    }

    #[tokio::test]
    async fn a_nonzero_exit_carries_the_stderr_tail() {
        let dir = tempfile::tempdir().unwrap();
        let path = script(&dir.path().join("bin"), "echo 'it broke' >&2; exit 3");
        let tool = Tool::new(path.to_string_lossy().to_string());
        let error = tool.run(&[]).await.unwrap_err();
        assert!(error.to_string().contains("it broke"), "{error}");
        assert!(error.to_string().contains("exit status 3"), "{error}");
    }

    #[test]
    fn a_missing_program_is_reported_as_not_installed() {
        let tool = Tool::new("definitely-not-a-real-program-nexa");
        assert!(matches!(
            tool.detect(),
            Err(BackendError::NotInstalled { .. })
        ));
    }
}
