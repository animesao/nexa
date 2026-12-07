//! Nix version detection.

use std::fmt;

use semver::Version;

use nexa_backend::BackendError;

/// Oldest Nix Nexa supports. `nix profile … --json` and `nix store verify` need this.
pub const MIN_NIX_VERSION: &str = "2.19.0";

/// A parsed `nix --version` string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NixVersion {
    /// Version number, e.g. `2.24.9`.
    pub version: Version,
    /// Full original line.
    pub raw: String,
}

impl NixVersion {
    /// Parse the first line of `nix --version`.
    ///
    /// Accepts `nix (Nix) 2.24.9`, `nix (Determinate Nix 3.5.2) 2.28.3`, `nix-env (Nix) 2.18.1`.
    ///
    /// # Errors
    /// [`BackendError::Parse`] when no version-like token is present.
    pub fn parse(output: &str) -> Result<Self, BackendError> {
        let raw = output.lines().next().unwrap_or_default().trim().to_string();
        // Nix prints `nix (Determinate Nix 3.5.2) 2.28.3`: the distribution's own version can
        // appear in the parentheses, so the last SemVer-looking token is the Nix version.
        let mut found: Option<Version> = None;
        for token in raw.split(|c: char| c.is_whitespace() || c == ')' || c == '(') {
            let candidate = token.trim().trim_start_matches('v');
            if let Ok(version) = Version::parse(candidate) {
                found = Some(version);
            }
        }
        if let Some(version) = found {
            return Ok(Self { version, raw });
        }
        Err(BackendError::Parse {
            subject: "nix --version".into(),
            detail: format!("no version number found in `{raw}`"),
        })
    }

    /// Whether this Nix is supported by Nexa.
    #[must_use]
    pub fn is_supported(&self) -> bool {
        self.version >= Version::new(2, 19, 0)
    }

    /// Reject an unsupported version.
    ///
    /// # Errors
    /// [`BackendError::UnsupportedVersion`] when below [`MIN_NIX_VERSION`].
    pub fn ensure_supported(&self) -> Result<(), BackendError> {
        if self.is_supported() {
            Ok(())
        } else {
            Err(BackendError::UnsupportedVersion {
                backend: "nix".into(),
                found: self.version.to_string(),
                supported: format!(">= {MIN_NIX_VERSION}"),
            })
        }
    }
}

impl fmt::Display for NixVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.version)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn parses_common_forms() {
        let cases = [
            ("nix (Nix) 2.24.9", "2.24.9"),
            ("nix (Determinate Nix 3.5.2) 2.28.3", "2.28.3"),
            ("nix-env (Nix) 2.18.1", "2.18.1"),
            ("nix (Nix) 3.0.0", "3.0.0"),
        ];
        for (input, expected) in cases {
            let version = NixVersion::parse(input).unwrap();
            assert_eq!(version.version.to_string(), expected, "input: {input}");
        }
    }

    #[test]
    fn rejects_garbage() {
        assert!(NixVersion::parse("command not found").is_err());
        assert!(NixVersion::parse("").is_err());
    }

    #[test]
    fn enforces_the_minimum() {
        assert!(
            NixVersion::parse("nix (Nix) 2.18.1")
                .unwrap()
                .ensure_supported()
                .is_err()
        );
        assert!(
            NixVersion::parse("nix (Nix) 2.19.0")
                .unwrap()
                .ensure_supported()
                .is_ok()
        );
        assert!(
            NixVersion::parse("nix (Nix) 2.30.1")
                .unwrap()
                .is_supported()
        );
    }
}
