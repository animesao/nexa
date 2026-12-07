//! The transport abstraction.

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;

use crate::error::NetworkError;

pub use url::Url;

/// Conditional request metadata carried between refreshes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conditional {
    /// `ETag` value from the previous response.
    pub etag: Option<String>,
    /// `Last-Modified` value from the previous response.
    pub last_modified: Option<String>,
}

impl Conditional {
    /// Whether there is anything to send.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.etag.is_none() && self.last_modified.is_none()
    }
}

/// A completed response.
#[derive(Debug, Clone)]
pub struct FetchResponse {
    /// Final URL after redirects.
    pub url: Url,
    /// HTTP status.
    pub status: u16,
    /// Response body.
    pub body: Vec<u8>,
    /// Cache validators for the next request.
    pub conditional: Conditional,
    /// Selected response headers (lowercase names).
    pub headers: BTreeMap<String, String>,
    /// Time spent, including retries.
    pub elapsed: Duration,
}

impl FetchResponse {
    /// Whether the server confirmed the cached copy is still valid.
    #[must_use]
    pub fn not_modified(&self) -> bool {
        self.status == 304
    }
}

/// Anything that can fetch bytes. Implemented by [`crate::HttpFetcher`] and by the offline
/// stub used in tests.
#[async_trait]
pub trait Fetcher: Send + Sync + std::fmt::Debug {
    /// Fetch a URL, optionally conditioned on a previous response.
    ///
    /// # Errors
    /// See [`NetworkError`].
    async fn get(
        &self,
        url: &Url,
        conditional: Option<&Conditional>,
    ) -> Result<FetchResponse, NetworkError>;
}
