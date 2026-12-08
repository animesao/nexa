//! Pinned flake references.
//!
//! Nexa requires every build input to be immutable. A `github:NixOS/nixpkgs` reference
//! resolves to whatever `nixpkgs` is today and is therefore rejected; the accepted form
//! pins a commit:
//!
//! ```text
//! github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7
//! git+https://example.org/pkg?rev=0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7
//! path:/absolute/path/to/flake            (local development only, never publishable)
//! ```

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::diagnostic::DiagnosticCode;

/// Kind of flake source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FlakeKind {
    /// `github:owner/repo/<rev>` — also `gitlab:`, `sourcehut:`.
    Forge,
    /// `git+https://…?rev=…`
    Git,
    /// `path:/…` local directory.
    Path,
    /// `tarball+https://…` with a pinned hash.
    Tarball,
}

/// A validated flake reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FlakeRef {
    /// Original text, verbatim.
    pub raw: String,
    /// Detected kind.
    pub kind: FlakeKind,
    /// The pinned revision, when the kind carries one.
    pub revision: Option<String>,
}

/// Why a flake reference is unacceptable.
#[derive(Debug, thiserror::Error)]
pub enum FlakeRefError {
    /// The reference is empty or just a prefix.
    #[error("flake reference is empty")]
    Empty,
    /// The reference has no scheme separator, or an unknown one.
    #[error("flake reference `{0}` has no supported scheme prefix")]
    UnknownScheme(String),
    /// A forge reference without a revision.
    #[error(
        "flake reference `{0}` is not pinned; append the commit, e.g. `github:owner/repo/<40-hex-commit>`"
    )]
    Unpinned(String),
    /// Malformed URL.
    #[error("flake reference `{0}` is malformed: {1}")]
    Malformed(String, String),
}

impl FlakeRefError {
    /// Stable code for this failure.
    #[must_use]
    pub fn code(&self) -> DiagnosticCode {
        match self {
            Self::Unpinned(_) => DiagnosticCode::FlakeUnpinned,
            Self::Empty | Self::UnknownScheme(_) | Self::Malformed(..) => {
                DiagnosticCode::FlakeSyntax
            }
        }
    }
}

impl FlakeRef {
    /// Parse and validate a flake reference.
    ///
    /// # Errors
    /// Returns [`FlakeRefError`] describing the defect.
    pub fn parse(raw: &str) -> Result<Self, FlakeRefError> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err(FlakeRefError::Empty);
        }
        let (scheme, rest) = raw
            .split_once(':')
            .ok_or_else(|| FlakeRefError::UnknownScheme(raw.to_string()))?;

        match scheme {
            "github" | "gitlab" | "sourcehut" => {
                let mut parts = rest.split('/');
                let owner = parts.next().unwrap_or_default();
                let repo = parts.next().unwrap_or_default();
                if owner.is_empty() || repo.is_empty() {
                    return Err(FlakeRefError::Malformed(
                        raw.to_string(),
                        "expected `<owner>/<repo>/<rev>`".into(),
                    ));
                }
                let rev = parts.next().filter(|r| is_commit_like(r));
                match rev {
                    Some(rev) => Ok(Self {
                        raw: raw.to_string(),
                        kind: FlakeKind::Forge,
                        revision: Some(rev.to_string()),
                    }),
                    None => Err(FlakeRefError::Unpinned(raw.to_string())),
                }
            }
            scheme if scheme.starts_with("git+") => {
                let url = format!("{}:{rest}", &scheme[4..]);
                let url = url
                    .parse::<url::Url>()
                    .map_err(|e| FlakeRefError::Malformed(raw.to_string(), e.to_string()))?;
                let rev = url
                    .query_pairs()
                    .find(|(k, _)| k == "rev" || k == "ref")
                    .filter(|(_, v)| is_commit_like(v))
                    .map(|(_, v)| v.to_string());
                match rev {
                    Some(rev) => Ok(Self {
                        raw: raw.to_string(),
                        kind: FlakeKind::Git,
                        revision: Some(rev),
                    }),
                    None => Err(FlakeRefError::Unpinned(raw.to_string())),
                }
            }
            "path" | "file" => {
                if !rest.starts_with('/') {
                    return Err(FlakeRefError::Malformed(
                        raw.to_string(),
                        "local flake paths must be absolute".into(),
                    ));
                }
                Ok(Self {
                    raw: raw.to_string(),
                    kind: FlakeKind::Path,
                    revision: None,
                })
            }
            "tarball+https" => {
                let ok = rest.parse::<url::Url>().is_ok() && rest.contains("narHash=");
                if ok {
                    Ok(Self {
                        raw: raw.to_string(),
                        kind: FlakeKind::Tarball,
                        revision: None,
                    })
                } else {
                    Err(FlakeRefError::Unpinned(raw.to_string()))
                }
            }
            other => Err(FlakeRefError::UnknownScheme(other.to_string())),
        }
    }

    /// Whether this reference points at a local directory.
    #[must_use]
    pub fn is_local(&self) -> bool {
        self.kind == FlakeKind::Path
    }

    /// Whether this reference may be published to a shared repository.
    ///
    /// Local paths are reproducible only on the publisher's machine, so they are refused
    /// by `nexa-publish`.
    #[must_use]
    pub fn is_publishable(&self) -> bool {
        !self.is_local()
    }
}

/// The length at which a revision is a full commit rather than an abbreviation.
///
/// `is_commit_like` accepts short revisions because a manifest is readable input; publication
/// requires a full one, because an abbreviation can become ambiguous as a repository grows.
pub const FULL_REVISION_LEN: usize = 40;

fn is_commit_like(value: &str) -> bool {
    value.len() >= 7 && value.len() <= 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

impl fmt::Display for FlakeRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

impl TryFrom<String> for FlakeRef {
    type Error = FlakeRefError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<FlakeRef> for String {
    fn from(value: FlakeRef) -> Self {
        value.raw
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

    const REV: &str = "0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7";

    #[test]
    fn accepts_pinned_forge_reference() {
        let r = FlakeRef::parse(&format!("github:NixOS/nixpkgs/{REV}")).unwrap();
        assert_eq!(r.kind, FlakeKind::Forge);
        assert_eq!(r.revision.as_deref(), Some(REV));
        assert!(r.is_publishable());
    }

    #[test]
    fn rejects_unpinned_forge_reference() {
        let err = FlakeRef::parse("github:NixOS/nixpkgs").unwrap_err();
        assert!(matches!(err, FlakeRefError::Unpinned(_)));
        assert_eq!(err.code(), DiagnosticCode::FlakeUnpinned);
    }

    #[test]
    fn rejects_branch_as_revision() {
        assert!(FlakeRef::parse("github:NixOS/nixpkgs/nixos-unstable").is_err());
    }

    #[test]
    fn flake_ref_deserialises_from_string() {
        #[derive(serde::Deserialize)]
        struct Holder {
            flake: FlakeRef,
        }
        let holder: Holder =
            toml::from_str(&format!("flake = \"github:NixOS/nixpkgs/{REV}\"\n")).unwrap();
        assert_eq!(holder.flake.kind, FlakeKind::Forge);
        assert!(toml::from_str::<Holder>("flake = \"github:NixOS/nixpkgs\"\n").is_err());
    }

    #[test]
    fn accepts_pinned_git_url() {
        let r = FlakeRef::parse(&format!("git+https://example.org/pkg?rev={REV}")).unwrap();
        assert_eq!(r.kind, FlakeKind::Git);
    }

    #[test]
    fn local_paths_are_not_publishable() {
        let r = FlakeRef::parse("path:/home/user/flake").unwrap();
        assert!(r.is_local());
        assert!(!r.is_publishable());
    }

    #[test]
    fn rejects_garbage() {
        for bad in ["", "nixpkgs", "ftp:/x", "github:", "github:onlyowner"] {
            assert!(FlakeRef::parse(bad).is_err(), "{bad:?} should be rejected");
        }
    }
}
