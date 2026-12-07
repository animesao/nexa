//! The transports `nexa sync` is allowed to use: `file://` and `https://`.
//!
//! Nothing else. A local mirror is a directory a user mounted or copied; an HTTPS origin is a
//! server that must present a valid certificate. `http://` is refused outright rather than
//! downgraded, because the metadata being fetched is what establishes trust and a plaintext
//! transport would make every signature check theatre.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use url::Url;

use nexa_network::{Conditional, FetchResponse, Fetcher, NetworkError};

/// Serve a repository directory over `file://`.
///
/// Reads are confined to the root: a URL whose path escapes it is refused rather than followed.
/// This is what makes a local mirror testable without a server, and it is how the integration
/// tests exercise the full TUF path with no network at all.
#[derive(Debug)]
pub struct FileFetcher {
    root: PathBuf,
}

impl FileFetcher {
    /// Create a fetcher rooted at `root`.
    ///
    /// # Errors
    /// [`NetworkError::Transport`] when `root` is not a directory.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, NetworkError> {
        let root = root.as_ref().to_path_buf();
        if !root.is_dir() {
            return Err(NetworkError::Transport {
                url: format!("file://{}", root.display()),
                detail: "not a directory".into(),
            });
        }
        Ok(Self {
            root: std::fs::canonicalize(&root).unwrap_or(root),
        })
    }

    fn resolve(&self, url: &Url) -> Result<PathBuf, NetworkError> {
        let relative = url.path().trim_start_matches('/');
        let mut path = self.root.clone();
        for segment in relative.split('/') {
            match segment {
                "" | "." => continue,
                ".." => {
                    return Err(NetworkError::Policy {
                        url: url.to_string(),
                        reason: "path escapes the repository root".into(),
                    });
                }
                segment => path.push(segment),
            }
        }
        Ok(path)
    }
}

#[async_trait]
impl Fetcher for FileFetcher {
    async fn get(
        &self,
        url: &Url,
        _conditional: Option<&Conditional>,
    ) -> Result<FetchResponse, NetworkError> {
        if url.scheme() != "file" {
            return Err(NetworkError::Policy {
                url: url.to_string(),
                reason: "the local transport only reads file:// URLs".into(),
            });
        }
        let started = std::time::Instant::now();
        let path = self.resolve(url)?;
        match std::fs::read(&path) {
            Ok(body) => {
                let mut headers = BTreeMap::new();
                headers.insert("content-length".to_string(), body.len().to_string());
                Ok(FetchResponse {
                    url: url.clone(),
                    status: 200,
                    body,
                    conditional: Conditional::default(),
                    headers,
                    elapsed: started.elapsed(),
                })
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(NetworkError::Status {
                    url: url.to_string(),
                    status: 404,
                })
            }
            Err(error) => Err(NetworkError::Transport {
                url: url.to_string(),
                detail: error.to_string(),
            }),
        }
    }
}

/// The directory behind a `file://` base URL.
///
/// # Errors
/// [`NetworkError::Policy`] for any other scheme.
pub fn directory_of(base: &Url) -> Result<PathBuf, NetworkError> {
    if base.scheme() != "file" {
        return Err(NetworkError::Policy {
            url: base.to_string(),
            reason: "not a file:// URL".into(),
        });
    }
    Ok(PathBuf::from(base.path()))
}

/// How long one sync attempt may take overall, per file.
#[must_use]
pub const fn default_request_timeout() -> Duration {
    Duration::from_secs(30)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[tokio::test]
    async fn reads_a_file_below_the_root() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("metadata")).unwrap();
        std::fs::write(dir.path().join("metadata/root.json"), b"{}").unwrap();
        let fetcher = FileFetcher::new(dir.path()).unwrap();
        let url = Url::parse(&format!(
            "file://{}/metadata/root.json",
            dir.path().display()
        ))
        .unwrap();
        let response = fetcher.get(&url, None).await.unwrap();
        assert_eq!(response.body, b"{}");
        assert_eq!(response.status, 200);
    }

    #[tokio::test]
    async fn a_missing_file_is_404() {
        let dir = tempfile::tempdir().unwrap();
        let fetcher = FileFetcher::new(dir.path()).unwrap();
        let url = Url::parse(&format!("file://{}/nope.json", dir.path().display())).unwrap();
        assert!(matches!(
            fetcher.get(&url, None).await,
            Err(NetworkError::Status { status: 404, .. })
        ));
    }

    #[tokio::test]
    async fn refuses_to_escape_the_root() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("..escaped"), b"x").ok();
        let fetcher = FileFetcher::new(dir.path()).unwrap();
        let url = Url::parse("file:///../../etc/passwd").unwrap();
        assert!(matches!(
            fetcher.get(&url, None).await,
            Err(NetworkError::Policy { .. })
        ));
    }

    #[tokio::test]
    async fn refuses_other_schemes() {
        let dir = tempfile::tempdir().unwrap();
        let fetcher = FileFetcher::new(dir.path()).unwrap();
        let url = Url::parse("https://example.org/x").unwrap();
        assert!(matches!(
            fetcher.get(&url, None).await,
            Err(NetworkError::Policy { .. })
        ));
    }

    #[test]
    fn a_missing_directory_is_not_a_fetcher() {
        assert!(FileFetcher::new("/nonexistent/nexa-test-path").is_err());
    }
}
