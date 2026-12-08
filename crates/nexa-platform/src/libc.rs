//! glibc or musl, determined by looking at an ELF interpreter rather than guessing.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::arch::Userland;

/// libc family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LibcFamily {
    /// glibc.
    Glibc,
    /// musl.
    Musl,
    /// Neither glibc nor musl (Bionic, uclibc, a static binary).
    Other,
    /// Not determinable.
    Unknown,
}

impl LibcFamily {
    /// Machine name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Glibc => "glibc",
            Self::Musl => "musl",
            Self::Other => "other",
            Self::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for LibcFamily {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What was found out about the libc.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Libc {
    /// Family.
    pub family: LibcFamily,
    /// Version, when the library reports one. Never guessed from the distribution version: a
    /// Debian 12 machine with a musl Nix install has two libcs and this is the one the observed
    /// binary uses.
    pub version: Option<String>,
    /// The interpreter the decision was based on, for `nexa platform --json`.
    pub evidence: Option<String>,
}

impl Libc {
    /// Unknown libc.
    #[must_use]
    pub fn unknown() -> Self {
        Self {
            family: LibcFamily::Unknown,
            version: None,
            evidence: None,
        }
    }

    /// Classify an ELF interpreter path (`PT_INTERP`).
    #[must_use]
    pub fn from_interpreter(interpreter: &str) -> Self {
        let interpreter = interpreter.trim();
        if interpreter.is_empty() {
            return Self::unknown();
        }
        let family = if interpreter.contains("ld-musl") || interpreter.contains("/musl/") {
            LibcFamily::Musl
        } else if interpreter.contains("ld-linux")
            || interpreter.contains("ld.so")
            || interpreter.ends_with("ld64.so.2")
        {
            LibcFamily::Glibc
        } else {
            LibcFamily::Other
        };
        Self {
            family,
            version: None,
            evidence: Some(interpreter.to_string()),
        }
    }

    /// The userspace flavour this libc implies.
    #[must_use]
    pub fn userland(&self) -> Userland {
        match self.family {
            LibcFamily::Glibc => Userland::Gnu,
            LibcFamily::Musl => Userland::Musl,
            LibcFamily::Other | LibcFamily::Unknown => Userland::Unknown,
        }
    }

    /// One-line summary for `nexa platform`.
    #[must_use]
    pub fn summary(&self) -> String {
        match (&self.version, self.family) {
            (Some(version), family) => format!("{family} {version}"),
            (None, family) => family.to_string(),
        }
    }

    /// Find the ELF interpreter of a binary and classify it.
    ///
    /// Reads the first 4 KiB of the file looking for the `PT_INTERP` string. This is a read-only
    /// inspection of a file we were pointed at, and it never executes it.
    #[must_use]
    pub fn from_binary(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else {
            return Self::unknown();
        };
        let window = bytes.get(..bytes.len().min(4096)).unwrap_or(&bytes);
        let text = String::from_utf8_lossy(window);
        for needle in ["ld-musl-", "ld-linux-", "ld-linux.", "/ld.so", "ld64.so"] {
            if let Some(index) = text.find(needle) {
                // The interpreter string is NUL-terminated; take up to the next NUL.
                let rest = text.get(index..).unwrap_or_default();
                let end = rest.find('\0').unwrap_or(rest.len());
                return Self::from_interpreter(rest.get(..end).unwrap_or_default());
            }
        }
        Self::unknown()
    }

    /// Classify the libc this process runs on.
    ///
    /// `/proc/self/exe` is the exact binary that is running, so this answers "what libc does Nexa
    /// run against", which is the only question that matters for its own ABI.
    #[must_use]
    pub fn detect() -> Self {
        let mut found = Self::from_binary(Path::new("/proc/self/exe"));
        if found.family == LibcFamily::Unknown {
            // A static binary has no interpreter; fall back to a file that always does.
            found = Self::from_binary(Path::new("/bin/sh"));
        }
        found
    }

    /// Where the glibc runtime would be, when the family is glibc.
    #[must_use]
    pub fn runtime_path(&self) -> Option<PathBuf> {
        self.evidence.as_ref().map(PathBuf::from)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn classifies_glibc_interpreters() {
        for path in [
            "/lib64/ld-linux-x86-64.so.2",
            "/lib/ld-linux-aarch64.so.1",
            "/lib64/ld-linux-x86-64.so.2 (0x00007f)",
        ] {
            assert_eq!(
                Libc::from_interpreter(path).family,
                LibcFamily::Glibc,
                "{path}"
            );
        }
    }

    #[test]
    fn classifies_musl_interpreters() {
        for path in [
            "/lib/ld-musl-x86_64.so.1",
            "/nix/store/x-musl-1.2.5/lib/ld-musl-aarch64.so.1",
        ] {
            assert_eq!(
                Libc::from_interpreter(path).family,
                LibcFamily::Musl,
                "{path}"
            );
        }
    }

    #[test]
    fn an_unknown_interpreter_is_other_not_a_guess() {
        let libc = Libc::from_interpreter("/system/bin/linker64");
        assert_eq!(libc.family, LibcFamily::Other);
    }

    #[test]
    fn empty_interpreter_is_unknown() {
        let libc = Libc::from_interpreter("  ");
        assert_eq!(libc.family, LibcFamily::Unknown);
        assert_eq!(libc.userland(), Userland::Unknown);
    }

    #[test]
    fn userland_follows_family() {
        assert_eq!(
            Libc::from_interpreter("/lib/ld-musl-x86_64.so.1").userland(),
            Userland::Musl
        );
        assert_eq!(
            Libc::from_interpreter("/lib64/ld-linux-x86-64.so.2").userland(),
            Userland::Gnu
        );
    }

    #[test]
    fn reading_a_missing_binary_is_unknown_not_a_panic() {
        assert_eq!(
            Libc::from_binary(Path::new("/nonexistent/binary")).family,
            LibcFamily::Unknown
        );
    }

    #[test]
    fn summary_includes_the_version_when_known() {
        let mut libc = Libc::from_interpreter("/lib64/ld-linux-x86-64.so.2");
        libc.version = Some("2.36".into());
        assert_eq!(libc.summary(), "glibc 2.36");
    }
}
