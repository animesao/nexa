//! SPDX licence identifiers.
//!
//! Nexa only accepts licences from a curated SPDX list. This is not a full SPDX parser: it
//! recognises the identifiers Nexa needs to reason about (copyleft vs permissive, and the
//! ones common in a Linux distribution), which is enough to keep `nexa-publish` honest
//! without pulling in one of the large SPDX data crates.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A validated SPDX licence expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct License(String);

/// Copyleft characteristics Nexa reasons about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LicenseFamily {
    /// Permissive licences (MIT, Apache-2.0, BSD, ISC, …).
    Permissive,
    /// Weak copyleft (LGPL, MPL, EPL).
    WeakCopyleft,
    /// Strong copyleft (GPL, AGPL).
    StrongCopyleft,
    /// Public domain dedication.
    PublicDomain,
    /// Proprietary redistribution is forbidden by policy.
    Restricted,
}

/// Curated list of accepted identifiers.
const ACCEPTED: &[(&str, LicenseFamily)] = &[
    ("0BSD", LicenseFamily::Permissive),
    ("Apache-2.0", LicenseFamily::Permissive),
    ("BSD-2-Clause", LicenseFamily::Permissive),
    ("BSD-3-Clause", LicenseFamily::Permissive),
    ("BSL-1.0", LicenseFamily::Permissive),
    ("CC0-1.0", LicenseFamily::PublicDomain),
    ("EPL-2.0", LicenseFamily::WeakCopyleft),
    ("ISC", LicenseFamily::Permissive),
    ("LGPL-2.1-only", LicenseFamily::WeakCopyleft),
    ("LGPL-2.1-or-later", LicenseFamily::WeakCopyleft),
    ("LGPL-3.0-only", LicenseFamily::WeakCopyleft),
    ("LGPL-3.0-or-later", LicenseFamily::WeakCopyleft),
    ("MIT", LicenseFamily::Permissive),
    ("MPL-2.0", LicenseFamily::WeakCopyleft),
    ("OFL-1.1", LicenseFamily::Permissive),
    ("Unlicense", LicenseFamily::PublicDomain),
    ("Zlib", LicenseFamily::Permissive),
    ("GPL-2.0-only", LicenseFamily::StrongCopyleft),
    ("GPL-2.0-or-later", LicenseFamily::StrongCopyleft),
    ("GPL-3.0-only", LicenseFamily::StrongCopyleft),
    ("GPL-3.0-or-later", LicenseFamily::StrongCopyleft),
    ("AGPL-3.0-only", LicenseFamily::StrongCopyleft),
    ("AGPL-3.0-or-later", LicenseFamily::StrongCopyleft),
    ("EUPL-1.2", LicenseFamily::WeakCopyleft),
    ("Proprietary", LicenseFamily::Restricted),
    ("LicenseRef-Nexa-Unfree", LicenseFamily::Restricted),
];

impl License {
    /// Validate a licence expression.
    ///
    /// Accepts a single accepted identifier or a conjunction/disjunction of them using
    /// `AND`, `OR` and `WITH <exception>` clauses.
    ///
    /// # Errors
    /// Returns the offending token when an identifier is not accepted.
    pub fn parse(expr: &str) -> Result<Self, String> {
        let expr = expr.trim();
        if expr.is_empty() {
            return Err("licence expression is empty".into());
        }
        if ACCEPTED.iter().any(|(id, _)| *id == expr) {
            return Ok(Self(expr.to_string()));
        }
        // Validate composite expressions token by token.
        for token in expr.split_ascii_whitespace() {
            match token {
                "AND" | "OR" | "WITH" => continue,
                // Exceptions are free-form identifiers after WITH; accept anything with an
                // SPDX-shaped name.
                t if t.starts_with("LicenseRef-") => continue,
                t => {
                    let known = ACCEPTED.iter().any(|(id, _)| *id == t);
                    let exception = t
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-.".contains(c));
                    if !known && !exception {
                        return Err(format!("unknown licence identifier `{t}`"));
                    }
                    if !known && !expr.contains(" WITH ") {
                        return Err(format!("unknown licence identifier `{t}`"));
                    }
                }
            }
        }
        Ok(Self(expr.to_string()))
    }

    /// The expression as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The dominant copyleft family, used by repository policy checks.
    #[must_use]
    pub fn family(&self) -> LicenseFamily {
        let mut family = LicenseFamily::Permissive;
        for token in self.0.split_ascii_whitespace() {
            if let Some((_, f)) = ACCEPTED.iter().find(|(id, _)| *id == token) {
                family = match (family, f) {
                    (_, LicenseFamily::Restricted) => LicenseFamily::Restricted,
                    (_, LicenseFamily::StrongCopyleft) => LicenseFamily::StrongCopyleft,
                    (LicenseFamily::StrongCopyleft, _) => LicenseFamily::StrongCopyleft,
                    (LicenseFamily::Restricted, _) => LicenseFamily::Restricted,
                    (LicenseFamily::WeakCopyleft, _) => LicenseFamily::WeakCopyleft,
                    (_, LicenseFamily::WeakCopyleft) => LicenseFamily::WeakCopyleft,
                    (LicenseFamily::PublicDomain, other) => *other,
                    (_, other) => *other,
                };
            }
        }
        family
    }
}

impl fmt::Display for License {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for License {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl TryFrom<String> for License {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<License> for String {
    fn from(value: License) -> Self {
        value.0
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
    fn accepts_common_licences() {
        for lic in ["MIT", "Apache-2.0", "GPL-3.0-or-later", "MPL-2.0"] {
            assert!(License::parse(lic).is_ok(), "{lic} should parse");
        }
    }

    #[test]
    fn accepts_composite_expressions() {
        let l = License::parse("MIT OR Apache-2.0").unwrap();
        assert_eq!(l.family(), LicenseFamily::Permissive);
        let g = License::parse("MIT AND GPL-3.0-only").unwrap();
        assert_eq!(g.family(), LicenseFamily::StrongCopyleft);
    }

    #[test]
    fn accepts_license_ref() {
        assert!(License::parse("LicenseRef-Nexa-Unfree").is_ok());
    }

    #[test]
    fn rejects_unknown_identifiers() {
        assert!(License::parse("").is_err());
        assert!(License::parse("WTFPL-9.9").is_err());
    }

    #[test]
    fn classifies_restricted() {
        assert_eq!(
            License::parse("Proprietary").unwrap().family(),
            LicenseFamily::Restricted
        );
    }
}
