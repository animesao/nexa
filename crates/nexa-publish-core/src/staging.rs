//! Staging a publication inside a repository tree.
//!
//! Publishing directly into the live tree has one failure mode that matters: a crash between
//! "write the manifest" and "sign the chain" leaves a package on disk that no client can see, and
//! a second attempt then has to decide whether that half-state was a publication. Staging makes
//! the answer obvious — everything is written under `.staging/`, and only a complete, verified
//! publication is moved into place.
//!
//! The move is not atomic across a whole tree, and does not pretend to be. What it guarantees is
//! the property that matters: **a package is published only after its metadata was signed and
//! verified**, and a failed attempt leaves the live tree byte-for-byte unchanged.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::error::{PublishError, io};

/// Directory inside a repository where an in-progress publication is assembled.
pub const STAGING_DIR: &str = ".staging";

/// What staging a publication produced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Staged {
    /// Where the content was staged (outside the served tree, under `.staging/`).
    pub directory: PathBuf,
    /// Package id.
    pub id: String,
    /// Version.
    pub version: String,
    /// When staging began.
    pub started_at: DateTime<Utc>,
}

/// Remove a staging directory left behind by an interrupted publication.
///
/// Called before every publication, because a stale staging directory is either debris from a
/// crash or another publisher's work-in-progress, and neither may be merged into this one.
///
/// # Errors
/// [`PublishError::Io`] when the directory exists and cannot be removed.
pub fn clear(root: &Path, id: &str) -> Result<(), PublishError> {
    let staging = root.join(STAGING_DIR);
    if staging.exists() {
        std::fs::remove_dir_all(&staging).map_err(io(&staging))?;
        tracing::warn!(
            repository = %root.display(),
            "removed a staging directory left by an interrupted publication of `{id}`"
        );
    }
    Ok(())
}

/// A predicate for "this path is inside the repository and not in staging".
///
/// # Errors
/// [`PublishError::Refused`] when the path is absolute, climbs out, or names the staging area.
pub fn live_path(root: &Path, id: &str, relative: &str) -> Result<PathBuf, PublishError> {
    let refuse = |why: &str| PublishError::Refused {
        id: id.to_string(),
        reason: format!("`{relative}` is not a publishable path: {why}"),
    };
    let path = Path::new(relative);
    if path.is_absolute() {
        return Err(refuse("it is absolute"));
    }
    for component in path.components() {
        match component {
            std::path::Component::Normal(part) => {
                if part == STAGING_DIR {
                    return Err(refuse("it names the staging directory"));
                }
            }
            std::path::Component::CurDir => {}
            _ => return Err(refuse("it has a parent or root component")),
        }
    }
    Ok(root.join(path))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn refuses_parent_references_and_absolute_paths() {
        let root = Path::new("/repo");
        for bad in [
            "../etc/passwd",
            "/etc/passwd",
            "packages/../../x",
            ".staging/x",
        ] {
            let error = live_path(root, "hello", bad).unwrap_err();
            assert!(
                error.to_string().contains("not a publishable path"),
                "{bad}: {error}"
            );
        }
    }

    #[test]
    fn accepts_ordinary_repository_paths() {
        let root = Path::new("/repo");
        let path = live_path(root, "hello", "packages/hello/1.0.0/package.toml").unwrap();
        assert_eq!(path, root.join("packages/hello/1.0.0/package.toml"));
    }

    #[test]
    fn clearing_a_staging_directory_removes_only_it() {
        let dir = tempfile::tempdir().unwrap();
        let staging = dir.path().join(STAGING_DIR);
        std::fs::create_dir_all(staging.join("packages")).unwrap();
        std::fs::write(dir.path().join("repository.json"), "{}").unwrap();
        clear(dir.path(), "hello").unwrap();
        assert!(!staging.exists());
        assert!(dir.path().join("repository.json").exists());
    }
}
