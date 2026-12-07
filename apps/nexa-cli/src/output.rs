//! Output conventions.
//!
//! Results go to stdout, progress and diagnostics to stderr, so `nexa search foo | grep` and
//! `nexa list --json | jq` both work. Everything here is plain text or JSON; no terminal-
//! control sequences are emitted, which keeps logs usable in CI and in pipes.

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

/// Print a section heading.
pub fn heading(text: &str) {
    println!("{text}");
}

/// Print a note to stderr, so it never pollutes piped output.
pub fn note(text: impl std::fmt::Display) {
    eprintln!("note: {text}");
}

/// Print a warning to stderr.
pub fn warn(text: impl std::fmt::Display) {
    eprintln!("warning: {text}");
}
