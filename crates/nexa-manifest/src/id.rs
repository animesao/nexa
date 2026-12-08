//! Package identifiers.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A validated Nexa package identifier.
///
/// Rules (documented in `docs/package-format/manifest.md`):
/// - 2..=64 characters, lowercase ASCII letters, digits and `-`,
/// - must start and end with a letter or digit,
/// - no consecutive hyphens,
/// - reserved names are rejected (`nexa`, `system`, `core`, `metadata`, ...).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PackageId(String);

/// Reasons a package id is unacceptable.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PackageIdError {
    /// Too short or too long.
    #[error("package id must be 2..=64 characters, got {0}")]
    Length(usize),
    /// Contains a disallowed character.
    #[error("package id contains disallowed character {0:?}; use lowercase a-z, 0-9 and '-'")]
    BadCharacter(char),
    /// Starts or ends with a hyphen.
    #[error("package id must start and end with a letter or digit")]
    Boundary,
    /// Two hyphens in a row.
    #[error("package id must not contain consecutive hyphens")]
    DoubleHyphen,
    /// A reserved name.
    #[error("`{0}` is a reserved package id")]
    Reserved(String),
}

impl PackageId {
    /// Names Nexa will not let a package claim.
    pub const RESERVED: &'static [&'static str] = &[
        "nexa",
        "nexa-core",
        "system",
        "core",
        "metadata",
        "registry",
        "profile",
        "generation",
        "root",
    ];

    /// Validate and wrap an identifier.
    ///
    /// # Errors
    /// Returns the first [`PackageIdError`] encountered.
    pub fn new(raw: impl Into<String>) -> Result<Self, PackageIdError> {
        let raw = raw.into();
        let len = raw.chars().count();
        if !(2..=64).contains(&len) {
            return Err(PackageIdError::Length(len));
        }
        if let Some(bad) = raw
            .chars()
            .find(|c| !c.is_ascii_lowercase() && !c.is_ascii_digit() && *c != '-')
        {
            return Err(PackageIdError::BadCharacter(bad));
        }
        let bytes = raw.as_bytes();
        if bytes.first().is_some_and(|b| *b == b'-') || bytes.last().is_some_and(|b| *b == b'-') {
            return Err(PackageIdError::Boundary);
        }
        if raw.contains("--") {
            return Err(PackageIdError::DoubleHyphen);
        }
        if Self::RESERVED.contains(&raw.as_str()) {
            return Err(PackageIdError::Reserved(raw));
        }
        Ok(Self(raw))
    }

    /// Borrow the identifier.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PackageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for PackageId {
    type Err = PackageIdError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl TryFrom<String> for PackageId {
    type Error = PackageIdError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<PackageId> for String {
    fn from(value: PackageId) -> Self {
        value.0
    }
}

impl AsRef<str> for PackageId {
    fn as_ref(&self) -> &str {
        &self.0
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

    #[test]
    fn accepts_ordinary_ids() {
        for id in ["firefox", "python3", "libre-office", "a1"] {
            assert!(PackageId::new(id).is_ok(), "{id} should be valid");
        }
    }

    #[test]
    fn rejects_malformed_ids() {
        assert_eq!(PackageId::new("a"), Err(PackageIdError::Length(1)));
        assert_eq!(
            PackageId::new("Firefox"),
            Err(PackageIdError::BadCharacter('F'))
        );
        assert_eq!(
            PackageId::new("fire_fox"),
            Err(PackageIdError::BadCharacter('_'))
        );
        assert_eq!(PackageId::new("-firefox"), Err(PackageIdError::Boundary));
        assert_eq!(PackageId::new("firefox-"), Err(PackageIdError::Boundary));
        assert_eq!(
            PackageId::new("fire--fox"),
            Err(PackageIdError::DoubleHyphen)
        );
        assert!(matches!(
            PackageId::new("system"),
            Err(PackageIdError::Reserved(_))
        ));
    }

    #[test]
    fn rejects_path_traversal_attempts() {
        assert!(PackageId::new("../etc/passwd").is_err());
        assert!(PackageId::new("a/../../b").is_err());
    }

    #[test]
    fn limits_length() {
        assert!(PackageId::new("a".repeat(65)).is_err());
        assert!(PackageId::new("a".repeat(64)).is_ok());
    }
}
