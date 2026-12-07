//! Supervised child-process execution.
//!
//! Nexa never builds shell command strings. Arguments are passed as a vector to
//! `Command::args`, which prevents shell interpolation of user-controlled input. Output is
//! captured with a hard cap so a misbehaving program cannot exhaust memory.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tracing::{debug, warn};

use crate::error::{BackendError, Result};

/// Default cap on captured output per stream.
pub const DEFAULT_OUTPUT_CAP: usize = 8 * 1024 * 1024;

/// Result of a successfully executed command.
#[derive(Debug, Clone)]
pub struct CommandOutcome {
    /// Program that ran.
    pub program: String,
    /// Arguments passed.
    pub args: Vec<String>,
    /// Exit code (`0` for success).
    pub status: i32,
    /// Captured stdout, capped and lossy-decoded.
    pub stdout: String,
    /// Captured stderr, capped and lossy-decoded.
    pub stderr: String,
    /// Wall-clock duration.
    pub duration: Duration,
}

impl CommandOutcome {
    /// Parse stdout as JSON.
    ///
    /// # Errors
    /// Returns [`BackendError::Parse`] with a truncated excerpt on invalid JSON.
    pub fn json<T: serde::de::DeserializeOwned>(&self, subject: &str) -> Result<T> {
        serde_json::from_str(&self.stdout).map_err(|err| BackendError::Parse {
            subject: subject.to_string(),
            detail: format!("{err}; output started with: {}", excerpt(&self.stdout, 400)),
        })
    }
}

fn excerpt(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if out.len() < text.len() {
        out.push('…');
    }
    out
}

fn trim_tail(text: &str) -> String {
    const TAIL: usize = 2000;
    if text.len() <= TAIL {
        return text.trim().to_string();
    }
    let start = text.len() - TAIL;
    let start = text
        .char_indices()
        .map(|(i, _)| i)
        .find(|i| *i >= start)
        .unwrap_or(0);
    format!("…{}", text[start..].trim())
}

/// A reusable command specification: program plus fixed arguments.
///
/// Build it once with [`ProcessRunner::command`], tailor it with the builder methods, then
/// execute. Nothing here ever invokes a shell.
#[derive(Debug, Clone)]
pub struct ProcessRunner {
    program: String,
    args: Vec<String>,
    env: Vec<(String, Option<String>)>,
    cwd: Option<PathBuf>,
    stdin: Option<String>,
    timeout: Duration,
    output_cap: usize,
}

impl ProcessRunner {
    /// Start building a command for `program`.
    #[must_use]
    pub fn command(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
            stdin: None,
            timeout: Duration::from_secs(900),
            output_cap: DEFAULT_OUTPUT_CAP,
        }
    }

    /// Append one argument.
    #[must_use]
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Append many arguments.
    #[must_use]
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Set an environment variable for the child.
    #[must_use]
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), Some(value.into())));
        self
    }

    /// Remove an inherited environment variable for the child.
    #[must_use]
    pub fn env_remove(mut self, key: impl Into<String>) -> Self {
        self.env.push((key.into(), None));
        self
    }

    /// Set the working directory.
    #[must_use]
    pub fn cwd(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cwd = Some(dir.into());
        self
    }

    /// Write this text to the child's stdin and close it.
    ///
    /// Used for backends that accept structured input on stdin, so secrets and untrusted
    /// content never appear in `argv` (visible in `ps`).
    #[must_use]
    pub fn stdin(mut self, text: impl Into<String>) -> Self {
        self.stdin = Some(text.into());
        self
    }

    /// Override the timeout (default 15 minutes).
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Override the per-stream output cap.
    #[must_use]
    pub fn output_cap(mut self, cap: usize) -> Self {
        self.output_cap = cap;
        self
    }

    /// Description used in error messages and logs.
    #[must_use]
    pub fn display(&self) -> String {
        let mut parts = Vec::with_capacity(self.args.len() + 1);
        parts.push(self.program.clone());
        parts.extend(self.args.iter().map(|a| shell_quote(a)));
        parts.join(" ")
    }

    /// Execute, returning an error for a missing binary, a timeout, or a non-zero exit.
    ///
    /// # Errors
    /// - [`BackendError::NotInstalled`] if the program cannot be spawned with `NotFound`.
    /// - [`BackendError::Timeout`] if the deadline passes; the child is killed.
    /// - [`BackendError::CommandFailed`] on non-zero exit.
    pub async fn run(self) -> Result<CommandOutcome> {
        match self.run_allow_failure().await? {
            outcome if outcome.status == 0 => Ok(outcome),
            outcome => Err(BackendError::CommandFailed {
                program: outcome.program,
                args: outcome.args,
                code: outcome.status,
                stderr: trim_tail(&outcome.stderr),
            }),
        }
    }

    /// Execute and return the outcome regardless of exit status.
    ///
    /// # Errors
    /// Only transport-level failures (missing binary, timeout, I/O).
    pub async fn run_allow_failure(self) -> Result<CommandOutcome> {
        let Self {
            program,
            args,
            env,
            cwd,
            stdin,
            timeout,
            output_cap,
        } = self;
        let started = Instant::now();
        debug!(program = %program, args = ?args, timeout_s = timeout.as_secs(), "spawning");

        let mut cmd = Command::new(&program);
        cmd.args(&args)
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut env_state: HashMap<&str, Option<&str>> = HashMap::new();
        for (key, value) in &env {
            env_state.insert(key.as_str(), value.as_deref());
        }
        for (key, value) in env_state {
            match value {
                Some(v) => cmd.env(key, v),
                None => cmd.env_remove(key),
            };
        }
        if let Some(dir) = &cwd {
            cmd.current_dir(dir);
        }

        let mut child = cmd
            .spawn()
            .map_err(|err| spawn_error(&program, err, cwd.as_deref()))?;

        if let Some(text) = stdin {
            let mut pipe = child
                .stdin
                .take()
                .ok_or_else(|| BackendError::Inconsistent("stdin pipe was not created".into()))?;
            let write = async move {
                pipe.write_all(text.as_bytes()).await?;
                pipe.shutdown().await
            };
            tokio::spawn(async move {
                if let Err(err) = write.await {
                    warn!(error = %err, "failed to write to child stdin");
                }
            });
        }

        let mut out_pipe = child.stdout.take();
        let mut err_pipe = child.stderr.take();
        let read_out = async {
            let mut buf = Vec::new();
            if let Some(pipe) = out_pipe.take() {
                let _ = pipe.take(output_cap as u64).read_to_end(&mut buf).await;
            }
            buf
        };
        let read_err = async {
            let mut buf = Vec::new();
            if let Some(pipe) = err_pipe.take() {
                let _ = pipe.take(output_cap as u64).read_to_end(&mut buf).await;
            }
            buf
        };

        let waited = async {
            let status = child.wait().await;
            let (out, err) = tokio::join!(read_out, read_err);
            (status, out, err)
        };

        let (status, out, err) = match tokio::time::timeout(timeout, waited).await {
            Ok(result) => result,
            Err(_) => {
                child.kill().await.ok();
                return Err(BackendError::Timeout { program, timeout });
            }
        };

        let status = status.map_err(|e| {
            BackendError::Inconsistent(format!("waiting for `{program}` failed: {e}"))
        })?;

        Ok(CommandOutcome {
            program,
            args,
            status: status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out).into_owned(),
            stderr: String::from_utf8_lossy(&err).into_owned(),
            duration: started.elapsed(),
        })
    }
}

fn spawn_error(program: &str, err: std::io::Error, cwd: Option<&Path>) -> BackendError {
    match err.kind() {
        std::io::ErrorKind::NotFound => BackendError::NotInstalled {
            binary: program.to_string(),
            hint: format!(
                "install `{program}` or add it to PATH; Nexa looks for it in the process environment"
            ),
        },
        _ => {
            let path = cwd.map_or_else(|| PathBuf::from(program), Path::to_path_buf);
            BackendError::io(path, err)
        }
    }
}

fn shell_quote(arg: &str) -> String {
    if arg
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_./:=@+,{}[]".contains(c))
    {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::*;

    #[tokio::test]
    async fn captures_stdout_and_status() {
        let outcome = ProcessRunner::command("sh")
            .arg("-c")
            .arg("printf hello")
            .run()
            .await
            .unwrap();
        assert_eq!(outcome.stdout, "hello");
        assert_eq!(outcome.status, 0);
    }

    #[tokio::test]
    async fn reports_non_zero_exit_with_stderr() {
        let err = ProcessRunner::command("sh")
            .arg("-c")
            .arg("echo boom >&2; exit 3")
            .run()
            .await
            .unwrap_err();
        match err {
            BackendError::CommandFailed { code, stderr, .. } => {
                assert_eq!(code, 3);
                assert!(stderr.contains("boom"));
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[tokio::test]
    async fn arguments_are_not_interpolated_by_a_shell() {
        let outcome = ProcessRunner::command("sh")
            .args(["-c", "printf '%s' \"$1\"", "sh"])
            .arg("; rm -rf /tmp/nexa-should-not-exist")
            .run()
            .await
            .unwrap();
        assert_eq!(outcome.stdout, "; rm -rf /tmp/nexa-should-not-exist");
    }

    #[tokio::test]
    async fn missing_binary_is_reported_as_not_installed() {
        let err = ProcessRunner::command("nexa-definitely-not-a-binary")
            .run()
            .await
            .unwrap_err();
        assert!(matches!(err, BackendError::NotInstalled { .. }));
    }

    #[tokio::test]
    async fn timeout_kills_the_child() {
        let err = ProcessRunner::command("sh")
            .args(["-c", "sleep 5"])
            .timeout(Duration::from_millis(150))
            .run()
            .await
            .unwrap_err();
        assert!(matches!(err, BackendError::Timeout { .. }));
    }

    #[tokio::test]
    async fn stdin_is_forwarded() {
        let outcome = ProcessRunner::command("cat")
            .stdin("payload")
            .run()
            .await
            .unwrap();
        assert_eq!(outcome.stdout, "payload");
    }
}
