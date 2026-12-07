//! Bounded on-disk metadata cache.
//!
//! The cache stores raw metadata bytes plus a small JSON sidecar holding the HTTP validators
//! and the generator version. A cache entry written by a different Nexa format version is
//! ignored rather than trusted, and the whole cache is size-capped so a hostile repository
//! cannot fill the disk.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::RepositoryError;

/// Sidecar recorded next to every cached body.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheEntryMeta {
    /// URL the body came from.
    pub url: String,
    /// When it was fetched.
    pub fetched_at: DateTime<Utc>,
    /// `ETag` validator, if the server sent one.
    pub etag: Option<String>,
    /// `Last-Modified` validator, if the server sent one.
    pub last_modified: Option<String>,
    /// Body length.
    pub length: u64,
    /// Cache format written by this build.
    pub cache_format: u32,
}

/// Cache format version.
pub const CACHE_FORMAT: u32 = 1;

/// Default cap: 64 MiB.
pub const DEFAULT_CACHE_LIMIT: u64 = 64 * 1024 * 1024;

/// A metadata cache rooted at a directory.
#[derive(Debug, Clone)]
pub struct MetadataCache {
    root: PathBuf,
    limit_bytes: u64,
}

impl MetadataCache {
    /// Create a cache at `root`, creating the directory if needed.
    ///
    /// # Errors
    /// [`RepositoryError::Cache`] if the directory cannot be created.
    pub fn open(root: impl Into<PathBuf>, limit_bytes: u64) -> Result<Self, RepositoryError> {
        let root = root.into();
        std::fs::create_dir_all(&root).map_err(|e| RepositoryError::Cache {
            path: root.clone(),
            detail: e.to_string(),
        })?;
        Ok(Self { root, limit_bytes })
    }

    /// Default cache rooted under `base`.
    #[must_use]
    pub fn with_default_limit(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            limit_bytes: DEFAULT_CACHE_LIMIT,
        }
    }

    fn key(url: &str) -> String {
        // Filesystem-safe, collision-resistant key: the full SHA-256 of the URL.
        nexa_security::hash::Digest::sha256(url.as_bytes()).to_hex()
    }

    /// Read a cached body if it exists, is well-formed, and was written by this build.
    ///
    /// Returns `(body, meta)`.
    ///
    /// # Errors
    /// [`RepositoryError::Cache`] only for unexpected I/O problems; a missing or corrupt
    /// entry is reported as `Ok(None)` so callers simply re-fetch.
    pub fn get(&self, url: &str) -> Result<Option<(Vec<u8>, CacheEntryMeta)>, RepositoryError> {
        let key = Self::key(url);
        let body_path = self.root.join(format!("{key}.body"));
        let meta_path = self.root.join(format!("{key}.json"));
        if !body_path.exists() || !meta_path.exists() {
            return Ok(None);
        }
        let meta_text = match std::fs::read_to_string(&meta_path) {
            Ok(text) => text,
            Err(_) => return Ok(None),
        };
        let Ok(meta) = serde_json::from_str::<CacheEntryMeta>(&meta_text) else {
            return Ok(None);
        };
        if meta.cache_format != CACHE_FORMAT {
            return Ok(None);
        }
        let body = match std::fs::read(&body_path) {
            Ok(body) => body,
            Err(_) => return Ok(None),
        };
        if body.len() as u64 != meta.length {
            return Ok(None);
        }
        Ok(Some((body, meta)))
    }

    /// Store a body and its metadata, evicting the oldest entries when over the limit.
    ///
    /// # Errors
    /// [`RepositoryError::Cache`] on write failure.
    pub fn put(
        &self,
        url: &str,
        body: &[u8],
        meta: &(Option<String>, Option<String>),
    ) -> Result<(), RepositoryError> {
        if body.len() as u64 > self.limit_bytes {
            return Err(RepositoryError::Cache {
                path: self.root.clone(),
                detail: format!(
                    "entry for `{url}` is {} bytes, above the {} byte cache limit",
                    body.len(),
                    self.limit_bytes
                ),
            });
        }
        self.evict_until(self.limit_bytes.saturating_sub(body.len() as u64))?;

        let key = Self::key(url);
        let entry = CacheEntryMeta {
            url: url.to_string(),
            fetched_at: Utc::now(),
            etag: meta.0.clone(),
            last_modified: meta.1.clone(),
            length: body.len() as u64,
            cache_format: CACHE_FORMAT,
        };
        let write = |path: PathBuf, bytes: &[u8]| -> Result<(), RepositoryError> {
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, bytes).map_err(|e| RepositoryError::Cache {
                path: tmp.clone(),
                detail: e.to_string(),
            })?;
            std::fs::rename(&tmp, &path).map_err(|e| RepositoryError::Cache {
                path,
                detail: e.to_string(),
            })
        };
        write(self.root.join(format!("{key}.body")), body)?;
        let meta_bytes = serde_json::to_vec(&entry).map_err(|e| RepositoryError::Cache {
            path: self.root.clone(),
            detail: e.to_string(),
        })?;
        write(self.root.join(format!("{key}.json")), &meta_bytes)?;
        Ok(())
    }

    /// Remove the entry for `url`.
    ///
    /// # Errors
    /// [`RepositoryError::Cache`] on I/O failure.
    pub fn invalidate(&self, url: &str) -> Result<(), RepositoryError> {
        let key = Self::key(url);
        for ext in ["body", "json"] {
            let path = self.root.join(format!("{key}.{ext}"));
            if path.exists() {
                std::fs::remove_file(&path).map_err(|e| RepositoryError::Cache {
                    path,
                    detail: e.to_string(),
                })?;
            }
        }
        Ok(())
    }

    /// Total size on disk of the cache.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.entries().iter().map(|(_, size)| size).sum()
    }

    fn entries(&self) -> Vec<(PathBuf, u64)> {
        let Ok(read) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("body") {
                continue;
            }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            out.push((path, size));
        }
        out
    }

    fn evict_until(&self, budget: u64) -> Result<(), RepositoryError> {
        let mut entries = self.entries();
        let mut total: u64 = entries.iter().map(|(_, size)| *size).sum();
        if total <= budget {
            return Ok(());
        }
        entries.sort_by_key(|(path, _)| {
            std::fs::metadata(path)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
        });
        for (path, size) in entries {
            if total <= budget {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
                let sidecar = path.with_extension("json");
                std::fs::remove_file(sidecar).ok();
            }
        }
        Ok(())
    }

    /// Root directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn round_trips_an_entry() {
        let dir = tempfile::tempdir().unwrap();
        let cache = MetadataCache::open(dir.path(), DEFAULT_CACHE_LIMIT).unwrap();
        let url = "https://example.org/index.json";
        assert!(cache.get(url).unwrap().is_none());

        cache
            .put(url, b"{\"a\":1}", &(Some("etag-1".into()), None))
            .unwrap();
        let (body, meta) = cache.get(url).unwrap().expect("cached");
        assert_eq!(body, b"{\"a\":1}");
        assert_eq!(meta.etag.as_deref(), Some("etag-1"));
        assert_eq!(meta.cache_format, CACHE_FORMAT);
    }

    #[test]
    fn corrupt_entry_is_treated_as_absent() {
        let dir = tempfile::tempdir().unwrap();
        let cache = MetadataCache::open(dir.path(), DEFAULT_CACHE_LIMIT).unwrap();
        let url = "https://example.org/x";
        cache.put(url, b"body", &(None, None)).unwrap();
        for entry in std::fs::read_dir(dir.path()).unwrap().flatten() {
            if entry.path().extension().and_then(|e| e.to_str()) == Some("body") {
                std::fs::write(entry.path(), b"truncated").unwrap();
            }
        }
        assert!(cache.get(url).unwrap().is_none());
    }

    #[test]
    fn evicts_when_over_budget() {
        let dir = tempfile::tempdir().unwrap();
        let cache = MetadataCache::open(dir.path(), 100).unwrap();
        cache
            .put("https://example.org/a", &[b'a'; 40], &(None, None))
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(10));
        cache
            .put("https://example.org/b", &[b'b'; 40], &(None, None))
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(10));
        cache
            .put("https://example.org/c", &[b'c'; 40], &(None, None))
            .unwrap();
        assert!(cache.size() <= 100);
        assert!(cache.get("https://example.org/c").unwrap().is_some());
    }

    #[test]
    fn refuses_oversized_entries() {
        let dir = tempfile::tempdir().unwrap();
        let cache = MetadataCache::open(dir.path(), 10).unwrap();
        assert!(
            cache
                .put("https://example.org/big", &[0; 11], &(None, None))
                .is_err()
        );
    }

    #[test]
    fn invalidate_removes_both_files() {
        let dir = tempfile::tempdir().unwrap();
        let cache = MetadataCache::open(dir.path(), DEFAULT_CACHE_LIMIT).unwrap();
        let url = "https://example.org/x";
        cache.put(url, b"body", &(None, None)).unwrap();
        assert!(cache.get(url).unwrap().is_some());
        cache.invalidate(url).unwrap();
        assert!(cache.get(url).unwrap().is_none());
    }
}
