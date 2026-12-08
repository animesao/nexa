//! Manifest schema versioning.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::ManifestError;

/// Highest manifest schema version this build understands.
pub const SUPPORTED_SCHEMA: u32 = 2;

/// A schema version, checked against [`SUPPORTED_SCHEMA`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SchemaVersion(pub u32);

impl SchemaVersion {
    /// Verify that this build can read the version.
    ///
    /// # Errors
    /// Returns [`ManifestError::Schema`] when the version is newer or zero.
    pub fn check(self) -> Result<Self, ManifestError> {
        if self.0 == 0 {
            return Err(ManifestError::Schema {
                found: 0,
                supported: SUPPORTED_SCHEMA,
            });
        }
        if self.0 > SUPPORTED_SCHEMA {
            return Err(ManifestError::Schema {
                found: self.0,
                supported: SUPPORTED_SCHEMA,
            });
        }
        Ok(self)
    }

    /// The version this build writes.
    #[must_use]
    pub const fn current() -> Self {
        Self(SUPPORTED_SCHEMA)
    }
}

impl fmt::Display for SchemaVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// The schema version in which `[[variants]]` was introduced.
///
/// A schema-1 manifest is not deprecated: it is read, published and installed exactly as before,
/// and `[build]` becomes one implicit `nexa` variant (see [`crate::Manifest::variants`]).
pub const VARIANTS_SCHEMA: u32 = 2;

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
    fn accepts_supported_and_rejects_newer() {
        assert!(SchemaVersion(1).check().is_ok());
        assert!(SchemaVersion(2).check().is_ok());
        assert!(matches!(
            SchemaVersion(3).check(),
            Err(ManifestError::Schema {
                found: 3,
                supported: 2
            })
        ));
        assert!(SchemaVersion(0).check().is_err());
    }

    #[test]
    fn schema_1_is_still_supported() {
        // Backwards compatibility is a promise: an existing repository must keep working. The
        // literal comparison is the point of the test, so the constant lint is silenced here.
        #[allow(clippy::assertions_on_constants)]
        {
            assert!(VARIANTS_SCHEMA > 1);
        }
        assert!(SchemaVersion(1).check().is_ok());
    }
}
