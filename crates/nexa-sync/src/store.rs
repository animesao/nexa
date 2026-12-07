//! The verified local copy of a repository.
//!
//! `nexa sync` writes a complete, self-contained repository tree — descriptor, signed metadata,
//! channel indexes and every manifest they name — into a staging directory and swaps it in with
//! two renames. The tree that is live at any moment is therefore either the previous verified
//! copy or the new one, never a mixture, and a failed sync leaves the previous copy readable.
//!
//! Everything in `current/` has already been checked against the TUF target digests. Reads do not
//! re-verify those digests (that is what the switch guarantees); they do validate the formats and
//! re-check each manifest against the index, which is cheap and catches local damage.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use nexa_manifest::Channel;
use nexa_repository::LocalRegistry;
use nexa_security::tuf::TrustedVersions;

use crate::error::SyncError;

/// The record written beside a verified copy, describing what it is and until when it is valid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncRecord {
    /// Record format; bumped when the layout changes so an old copy is discarded rather than
    /// misread.
    pub format: u32,
    /// Repository id the copy belongs to.
    pub repository: String,
    /// URL the copy was fetched from.
    pub url: String,
    /// Repository descriptor id (duplicated deliberately: this file is read without parsing the
    /// descriptor, and a mismatch between the two is a corruption worth reporting).
    pub descriptor_id: String,
    /// When the copy was written.
    pub synced_at: DateTime<Utc>,
    /// When the signed metadata that justifies this copy stops being valid.
    pub expires: DateTime<Utc>,
    /// Metadata versions this copy was built from.
    pub versions: TrustedVersions,
    /// Fingerprint of the root of trust the copy was verified against.
    pub root_fingerprint: String,
    /// Channels included in the copy.
    pub channels: Vec<Channel>,
    /// Number of files copied (descriptor, metadata, indexes, manifests).
    pub files: usize,
    /// Total bytes copied.
    pub bytes: u64,
}

/// Record format written by this build.
pub const RECORD_FORMAT: u32 = 1;

/// File name of the record inside a copy.
pub const RECORD_NAME: &str = "sync.json";

/// A directory holding one verified copy.
#[derive(Debug, Clone)]
pub struct VerifiedCopy {
    directory: PathBuf,
    record: SyncRecord,
}

impl VerifiedCopy {
    /// Open a copy directory, reading and validating its record.
    ///
    /// # Errors
    /// [`SyncError::OfflineMissing`] when there is no copy (no record), [`SyncError::Record`] when
    /// the record exists but cannot be used.
    pub fn open(directory: impl Into<PathBuf>, id: &str) -> Result<Self, SyncError> {
        let directory = directory.into();
        let path = directory.join(RECORD_NAME);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(SyncError::OfflineMissing { id: id.to_string() });
            }
            Err(source) => return Err(SyncError::Io { path, source }),
        };
        let record: SyncRecord =
            serde_json::from_str(&text).map_err(|e| SyncError::Record {
                path: path.clone(),
                detail: e.to_string(),
            })?;
        if record.format != RECORD_FORMAT {
            return Err(SyncError::Record {
                path,
                detail: format!(
                    "the copy uses record format {}; this Nexa reads format {RECORD_FORMAT} - run \
                     `nexa sync {}` again",
                    record.format, record.repository
                ),
            });
        }
        if record.repository != id {
            return Err(SyncError::Record {
                path,
                detail: format!(
                    "the copy belongs to repository `{}`, not `{id}`",
                    record.repository
                ),
            });
        }
        Ok(Self { directory, record })
    }

    /// The record describing this copy.
    #[must_use]
    pub fn record(&self) -> &SyncRecord {
        &self.record
    }

    /// The directory the copy lives in.
    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// How old the copy is at `now`.
    #[must_use]
    pub fn age(&self, now: DateTime<Utc>) -> chrono::Duration {
        now.signed_duration_since(self.record.synced_at)
    }

    /// Whether the metadata behind this copy has expired at `now`.
    #[must_use]
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.record.expires <= now
    }

    /// Open the copy as a package source.
    ///
    /// # Errors
    /// [`SyncError::OfflineExpired`] when the copy has expired and `allow_expired` is false;
    /// [`SyncError::Repository`] when the tree itself is damaged.
    pub fn registry(&self, now: DateTime<Utc>, allow_expired: bool) -> Result<LocalRegistry, SyncError> {
        if !allow_expired && self.is_expired(now) {
            return Err(SyncError::OfflineExpired {
                id: self.record.repository.clone(),
                expired: self.record.expires,
            });
        }
        Ok(LocalRegistry::open(&self.directory)?)
    }
}

/// Where the copies of one repository live: `<cache>/repositories/<id>/`.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// A store rooted at `<cache>/repositories` (or wherever the caller points it).
    #[must_use]
    pub fn new(cache_root: impl Into<PathBuf>) -> Self {
        Self {
            root: cache_root.into().join("repositories"),
        }
    }

    /// The directory of the repository's store.
    #[must_use]
    pub fn repository_dir(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    /// The live copy, if there is one.
    ///
    /// # Errors
    /// [`SyncError::Record`] when a copy exists but its record is unusable.
    pub fn current(&self, id: &str) -> Result<Option<VerifiedCopy>, SyncError> {
        let directory = self.repository_dir(id).join("current");
        if !directory.join(RECORD_NAME).exists() {
            return Ok(None);
        }
        VerifiedCopy::open(directory, id).map(Some)
    }

    /// The live copy or an error saying how to make one.
    ///
    /// # Errors
    /// [`SyncError::OfflineMissing`] when there is no copy, [`SyncError::Record`] when it is
    /// unusable.
    pub fn require_current(&self, id: &str) -> Result<VerifiedCopy, SyncError> {
        self.current(id)?
            .ok_or_else(|| SyncError::OfflineMissing { id: id.to_string() })
    }

    /// Stage a new copy and return the directory to fill.
    ///
    /// A half-written staging directory from a killed process is removed first: it was never
    /// live, so nothing depends on it.
    ///
    /// # Errors
    /// I/O failures.
    pub fn stage(&self, id: &str) -> Result<PathBuf, SyncError> {
        let repository = self.repository_dir(id);
        std::fs::create_dir_all(&repository).map_err(SyncError::io(&repository))?;
        let staging = repository.join("staging");
        if staging.exists() {
            std::fs::remove_dir_all(&staging).map_err(SyncError::io(&staging))?;
        }
        std::fs::create_dir_all(&staging).map_err(SyncError::io(&staging))?;
        Ok(staging)
    }

    /// Swap a filled staging directory in as the live copy.
    ///
    /// Two renames: the old copy becomes `previous`, the staged one becomes `current`. If the
    /// process dies between them, `previous` holds a complete copy and [`Store::recover`] puts it
    /// back.
    ///
    /// # Errors
    /// I/O failures.
    pub fn commit(&self, id: &str) -> Result<PathBuf, SyncError> {
        let repository = self.repository_dir(id);
        let staging = repository.join("staging");
        let current = repository.join("current");
        let previous = repository.join("previous");
        if previous.exists() {
            std::fs::remove_dir_all(&previous).map_err(SyncError::io(&previous))?;
        }
        if current.exists() {
            std::fs::rename(&current, &previous).map_err(SyncError::io(&current))?;
        }
        std::fs::rename(&staging, &current).map_err(SyncError::io(&current))?;
        sync_dir(&repository)?;
        Ok(current)
    }

    /// Discard a staged copy after a failure, leaving the live copy alone.
    ///
    /// # Errors
    /// I/O failures.
    pub fn discard_staged(&self, id: &str) -> Result<(), SyncError> {
        let staging = self.repository_dir(id).join("staging");
        if staging.exists() {
            std::fs::remove_dir_all(&staging).map_err(SyncError::io(&staging))?;
        }
        Ok(())
    }

    /// Finish a swap that was interrupted, and drop the old copy once the new one is live.
    ///
    /// Called before every sync. It is the only automatic repair Nexa performs on the cache, and
    /// it only ever restores a copy that was previously live — it never deletes the live one.
    ///
    /// # Errors
    /// I/O failures.
    pub fn recover(&self, id: &str) -> Result<Recovery, SyncError> {
        let repository = self.repository_dir(id);
        let current = repository.join("current");
        let previous = repository.join("previous");
        let staging = repository.join("staging");
        let mut recovery = Recovery::default();
        if !current.exists() && previous.exists() {
            std::fs::rename(&previous, &current).map_err(SyncError::io(&previous))?;
            recovery.restored_previous = true;
            tracing::warn!(
                repository = id,
                "the previous verified copy was restored after an interrupted sync"
            );
        }
        if previous.exists() {
            std::fs::remove_dir_all(&previous).map_err(SyncError::io(&previous))?;
            recovery.removed_previous = true;
        }
        if staging.exists() {
            std::fs::remove_dir_all(&staging).map_err(SyncError::io(&staging))?;
            recovery.removed_staging = true;
        }
        Ok(recovery)
    }
}

/// What [`Store::recover`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Recovery {
    /// A `previous` directory was put back as `current`.
    pub restored_previous: bool,
    /// An old `previous` directory was removed.
    pub removed_previous: bool,
    /// A staged, never-live directory was removed.
    pub removed_staging: bool,
}

impl Recovery {
    /// Whether anything was changed.
    #[must_use]
    pub fn is_noop(&self) -> bool {
        *self == Self::default()
    }
}

/// Write a file, creating its parent directories, through a temporary file and a rename.
///
/// # Errors
/// I/O failures.
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<(), SyncError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(SyncError::io(parent))?;
    }
    let tmp = path.with_extension("tmp-sync");
    std::fs::write(&tmp, bytes).map_err(SyncError::io(&tmp))?;
    std::fs::rename(&tmp, path).map_err(SyncError::io(path))
}

fn sync_dir(dir: &Path) -> Result<(), SyncError> {
    #[cfg(unix)]
    {
        let file = std::fs::File::open(dir).map_err(SyncError::io(dir))?;
        file.sync_all().map_err(SyncError::io(dir))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    fn record(id: &str) -> SyncRecord {
        SyncRecord {
            format: RECORD_FORMAT,
            repository: id.into(),
            url: "https://example.invalid/".into(),
            descriptor_id: id.into(),
            synced_at: Utc::now(),
            expires: Utc::now() + chrono::Duration::hours(1),
            versions: TrustedVersions::default(),
            root_fingerprint: "0".repeat(64),
            channels: vec![Channel::Stable],
            files: 3,
            bytes: 100,
        }
    }

    #[test]
    fn missing_copy_is_reported_as_missing() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        assert!(store.current("r").unwrap().is_none());
        assert!(matches!(
            store.require_current("r"),
            Err(SyncError::OfflineMissing { .. })
        ));
    }

    #[test]
    fn a_record_of_another_repository_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let staging = store.stage("r").unwrap();
        write_file(
            &staging.join(RECORD_NAME),
            &serde_json::to_vec(&record("other")).unwrap(),
        )
        .unwrap();
        store.commit("r").unwrap();
        assert!(matches!(
            store.current("r"),
            Err(SyncError::Record { .. })
        ));
    }

    #[test]
    fn an_unreadable_format_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let mut rec = record("r");
        rec.format = 99;
        let staging = store.stage("r").unwrap();
        write_file(
            &staging.join(RECORD_NAME),
            &serde_json::to_vec(&rec).unwrap(),
        )
        .unwrap();
        store.commit("r").unwrap();
        let error = store.current("r").unwrap_err();
        assert!(error.to_string().contains("format 99"), "{error}");
    }

    #[test]
    fn commit_keeps_the_old_copy_until_the_next_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let staging = store.stage("r").unwrap();
        write_file(
            &staging.join(RECORD_NAME),
            &serde_json::to_vec(&record("r")).unwrap(),
        )
        .unwrap();
        store.commit("r").unwrap();

        let staging = store.stage("r").unwrap();
        write_file(&staging.join("marker"), b"second").unwrap();
        write_file(
            &staging.join(RECORD_NAME),
            &serde_json::to_vec(&record("r")).unwrap(),
        )
        .unwrap();
        store.commit("r").unwrap();

        let repository = store.repository_dir("r");
        assert!(repository.join("current/marker").exists());
        assert!(repository.join("previous").exists());

        let recovery = store.recover("r").unwrap();
        assert!(!recovery.restored_previous);
        assert!(recovery.removed_previous);
        assert!(!repository.join("previous").exists());
        assert!(repository.join("current/marker").exists());
    }

    #[test]
    fn recovery_restores_a_copy_whose_swap_was_interrupted() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let repository = store.repository_dir("r");
        // The state a crash between the two renames leaves behind.
        std::fs::create_dir_all(repository.join("previous")).unwrap();
        write_file(
            &repository.join("previous").join(RECORD_NAME),
            &serde_json::to_vec(&record("r")).unwrap(),
        )
        .unwrap();
        std::fs::create_dir_all(repository.join("staging")).unwrap();

        let recovery = store.recover("r").unwrap();
        assert!(recovery.restored_previous);
        assert!(recovery.removed_staging);
        assert!(store.current("r").unwrap().is_some());
    }

    #[test]
    fn a_discarded_staging_directory_leaves_the_live_copy_alone() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let staging = store.stage("r").unwrap();
        write_file(
            &staging.join(RECORD_NAME),
            &serde_json::to_vec(&record("r")).unwrap(),
        )
        .unwrap();
        store.commit("r").unwrap();
        store.stage("r").unwrap();
        store.discard_staged("r").unwrap();
        assert!(store.current("r").unwrap().is_some());
    }

    #[test]
    fn expiry_is_reported_against_the_recorded_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let mut rec = record("r");
        rec.expires = Utc::now() - chrono::Duration::minutes(5);
        let staging = store.stage("r").unwrap();
        write_file(
            &staging.join(RECORD_NAME),
            &serde_json::to_vec(&rec).unwrap(),
        )
        .unwrap();
        store.commit("r").unwrap();
        let copy = store.require_current("r").unwrap();
        assert!(copy.is_expired(Utc::now()));
        assert!(matches!(
            copy.registry(Utc::now(), false),
            Err(SyncError::OfflineExpired { .. })
        ));
    }
}
