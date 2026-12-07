//! Output conventions.
//!
//! Results go to stdout, progress and diagnostics to stderr, so `nexa search foo | grep` and
//! `nexa list --json | jq` both work. Everything here is plain text or JSON; no terminal-
//! control sequences are emitted, which keeps logs usable in CI and in pipes.

// This module *is* the program's terminal output: `print!`/`eprintln!` are the point of it, and
// routing every line through a writer would add a failure mode (`BrokenPipe` on `nexa list |
// head`) to the one place users notice it least.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use serde::Serialize;

/// Whether the caller asked for machine-readable output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Human-readable text.
    Text,
    /// JSON, one document.
    Json,
}

impl Format {
    /// From a boolean flag.
    #[must_use]
    pub fn from_flag(json: bool) -> Self {
        if json { Self::Json } else { Self::Text }
    }

    /// Whether this is JSON.
    #[must_use]
    pub fn is_json(self) -> bool {
        self == Self::Json
    }
}

/// Print a serialisable value as one JSON document.
///
/// # Errors
/// Serialisation failures, which for the types Nexa prints cannot happen; the error is
/// propagated rather than unwrapped so a future type cannot silently panic the CLI.
pub fn json<T: Serialize>(value: &T) -> anyhow::Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

/// Print a line to stdout.
pub fn line(text: impl std::fmt::Display) {
    println!("{text}");
}

/// Print a note to stderr, so it never pollutes piped output.
pub fn note(text: impl std::fmt::Display) {
    eprintln!("note: {text}");
}

/// Print the error chain to stderr.
///
/// The chain (`install failed: resolution failed: no package \`foo\``) is what a user can act
/// on, so it is printed in full rather than as a debug dump.
pub fn error(error: &anyhow::Error) {
    eprintln!("error: {error:#}");
}

/// Print a warning to stderr.
pub fn warn(text: impl std::fmt::Display) {
    eprintln!("warning: {text}");
}
