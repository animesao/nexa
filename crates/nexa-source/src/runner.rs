//! Running a program, behind a seam.
//!
//! Every adapter that talks to a tool (`nix`, `makepkg`, `pacman`, `git`) needs to run it, and every
//! one of those adapters needs to be testable without the tool being installed. This module is the
//! seam: an [`Invocation`] describes a command, a [`Runner`] executes it, and the only production
//! implementation delegates to [`nexa_backend::ProcessRunner`] so that the no-shell, output-cap and
//! timeout rules are the ones the rest of Nexa already relies on.
//!
//! Nothing here ever builds a shell string. [`Invocation`] holds an argument vector, which is what
//! makes "a package name with a `;` in it" a non-event rather than an injection.

use std::path::PathBuf;
use std::time::Duration;

use async_trait::async_trait;
use nexa_backend::CommandOutcome;

/// One command to run: program, argument vector, environment, directory, deadline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    /// The program, as a bare name (`nix`) or a path.
    pub program: String,
    /// Arguments, always passed as separate words.
    pub args: Vec<String>,
    /// Environment entries; `None` removes an inherited variable.
    pub env: Vec<(String, Option<String>)>,
    /// Working directory, when it matters (a PKGBUILD build directory).
    pub cwd: Option<PathBuf>,
    /// Text for stdin, when the tool reads it.
    pub stdin: Option<String>,
    /// Deadline for the whole command.
    pub timeout: Duration,
}

impl Invocation {
    /// A program with no arguments yet.
    #[must_use]
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
            stdin: None,
            timeout: Duration::from_secs(120),
        }
    }

    /// Add one argument.
    #[must_use]
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Add several.
    #[must_use]
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Set one environment variable.
    #[must_use]
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), Some(value.into())));
        self
    }

    /// Remove one inherited environment variable.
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

    /// Set stdin.
    #[must_use]
    pub fn stdin(mut self, text: impl Into<String>) -> Self {
        self.stdin = Some(text.into());
        self
    }

    /// Set the deadline.
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

/// Why a command could not be run at all.
///
/// A non-zero exit is *not* an error here: several tools answer a question by exiting non-zero
/// (`nix search` when nothing matches), and only the adapter knows which is which. The exit code is
/// in the [`CommandOutcome`]; this enum is for the cases where there is no outcome.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RunnerError {
    /// The program is not installed.
    #[error("`{program}` is not installed")]
    NotInstalled {
        /// Program that was missing.
        program: String,
    },
    /// The deadline passed and the child was killed.
    #[error("`{program}` did not finish within {timeout:?}")]
    Timeout {
        /// Program.
        program: String,
        /// Deadline that was exceeded.
        timeout: Duration,
    },
    /// The child could not be spawned or its output could not be read.
    #[error("could not run `{program}`: {detail}")]
    Spawn {
        /// Program.
        program: String,
        /// What happened.
        detail: String,
    },
}

impl RunnerError {
    /// Whether the same command might work on a later attempt.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Timeout { .. })
    }
}

/// Anything that can run an [`Invocation`].
#[async_trait]
pub trait Runner: Send + Sync + std::fmt::Debug {
    /// Run it and return the outcome, whatever the exit status.
    ///
    /// # Errors
    /// [`RunnerError`] when there is no outcome: missing program, timeout, I/O failure.
    async fn run(&self, invocation: &Invocation) -> Result<CommandOutcome, RunnerError>;
}

/// The real thing: [`nexa_backend::ProcessRunner`], with its timeouts and output caps.
#[derive(Debug, Clone, Copy, Default)]
pub struct LiveRunner;

#[async_trait]
impl Runner for LiveRunner {
    async fn run(&self, invocation: &Invocation) -> Result<CommandOutcome, RunnerError> {
        let mut command = nexa_backend::ProcessRunner::command(invocation.program.clone())
            .args(invocation.args.clone())
            .timeout(invocation.timeout);
        for (key, value) in &invocation.env {
            command = match value {
                Some(value) => command.env(key.clone(), value.clone()),
                None => command.env_remove(key.clone()),
            };
        }
        if let Some(dir) = &invocation.cwd {
            command = command.cwd(dir.clone());
        }
        if let Some(text) = &invocation.stdin {
            command = command.stdin(text.clone());
        }
        command
            .run_allow_failure()
            .await
            .map_err(|error| match error {
                nexa_backend::BackendError::NotInstalled { .. } => RunnerError::NotInstalled {
                    program: invocation.program.clone(),
                },
                nexa_backend::BackendError::Timeout { .. } => RunnerError::Timeout {
                    program: invocation.program.clone(),
                    timeout: invocation.timeout,
                },
                other => RunnerError::Spawn {
                    program: invocation.program.clone(),
                    detail: other.to_string(),
                },
            })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn an_invocation_is_an_argument_vector_not_a_string() {
        // The property that matters: a package name that looks like shell syntax stays one word.
        let invocation = Invocation::new("makepkg")
            .arg("--syncdeps")
            .arg("pkg; rm -rf /");
        assert_eq!(invocation.args.len(), 2);
        // One element, metacharacters intact. A space inside an argument is ordinary
        // (`--override-input` values have them); what must never happen is the vector being
        // joined into a string and re-split, which would turn this into three arguments.
        assert_eq!(
            invocation.args.get(1).map(String::as_str),
            Some("pkg; rm -rf /")
        );
        assert!(!invocation.args.iter().any(|arg| arg == "rm"));
        assert!(!invocation.args.iter().any(|arg| arg == "/"));
    }

    #[test]
    fn environment_can_be_added_and_removed() {
        let invocation = Invocation::new("nix")
            .env("NIX_CONFIG", "experimental-features = nix-command flakes")
            .env_remove("NIX_PATH");
        assert_eq!(
            invocation.env,
            vec![
                (
                    "NIX_CONFIG".to_string(),
                    Some("experimental-features = nix-command flakes".to_string())
                ),
                ("NIX_PATH".to_string(), None),
            ]
        );
    }

    #[test]
    fn a_runner_error_says_what_to_install() {
        let error = RunnerError::NotInstalled {
            program: "makepkg".into(),
        };
        assert_eq!(error.to_string(), "`makepkg` is not installed");
        assert!(!error.is_transient());
        assert!(
            RunnerError::Timeout {
                program: "nix".into(),
                timeout: Duration::from_secs(30)
            }
            .is_transient()
        );
    }
}
