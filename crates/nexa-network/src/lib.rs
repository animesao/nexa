//! HTTP transport for Nexa.
//!
//! ```
//! use nexa_network::{FetchPolicy, HttpFetcher, Fetcher, Url};
//! # async fn demo() -> Result<(), nexa_network::NetworkError> {
//! let fetcher = HttpFetcher::new(FetchPolicy::default())?;
//! // `Url::parse` fails with its own error type, which `NetworkError` does not convert from.
//! let url = Url::parse("https://example.org/index.json").expect("a literal URL parses");
//! let response = fetcher.get(&url, None).await?;
//! println!("{} bytes, status {}", response.body.len(), response.status);
//! # Ok(())
//! # }
//! ```

#![deny(missing_docs)]
#![forbid(unsafe_code)]

mod client;
mod error;
mod fetch;

pub use client::{FetchPolicy, HttpFetcher};
pub use error::NetworkError;
pub use fetch::{Conditional, FetchResponse, Fetcher};
pub use url::Url;
