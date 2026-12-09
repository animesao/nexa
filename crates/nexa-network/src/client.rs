//! The HTTP client implementation.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::StreamExt as _;
use tracing::{debug, warn};

use crate::error::NetworkError;
use crate::fetch::{Conditional, FetchResponse, Fetcher, Url};

/// Transport behaviour.
#[derive(Debug, Clone)]
pub struct FetchPolicy {
    /// Maximum accepted body size in bytes.
    pub max_body_bytes: u64,
    /// Overall deadline per attempt.
    pub request_timeout: Duration,
    /// Number of additional attempts after a retryable failure.
    pub retries: u32,
    /// Base backoff delay; doubled per attempt.
    pub backoff: Duration,
    /// Allow `http://` for loopback hosts only (local registries, tests).
    pub allow_plaintext_loopback: bool,
    /// User agent sent with every request.
    pub user_agent: String,
}

impl Default for FetchPolicy {
    fn default() -> Self {
        Self {
            max_body_bytes: 128 * 1024 * 1024,
            request_timeout: Duration::from_secs(60),
            retries: 2,
            backoff: Duration::from_millis(250),
            allow_plaintext_loopback: false,
            user_agent: format!("nexa/{}", env!("CARGO_PKG_VERSION")),
        }
    }
}

/// A `reqwest`-backed fetcher that enforces [`FetchPolicy`].
#[derive(Debug, Clone)]
pub struct HttpFetcher {
    client: reqwest::Client,
    policy: FetchPolicy,
}

impl HttpFetcher {
    /// Build a client.
    ///
    /// # Errors
    /// Returns [`NetworkError::Transport`] when the TLS backend cannot be initialised.
    pub fn new(policy: FetchPolicy) -> Result<Self, NetworkError> {
        let client = reqwest::Client::builder()
            .user_agent(policy.user_agent.clone())
            .timeout(policy.request_timeout)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                // Redirects may not change scheme or host: a signed metadata URL must not be
                // bounced to an attacker-controlled origin.
                if attempt.previous().len() >= 4 {
                    return attempt.error(std::io::Error::other("too many redirects"));
                }
                let target = attempt.url().clone();
                let origin = attempt.previous().first().cloned();
                match origin {
                    Some(first)
                        if first.scheme() == target.scheme()
                            && first.host_str() == target.host_str() =>
                    {
                        attempt.follow()
                    }
                    _ => attempt.error(std::io::Error::other("cross-origin redirect refused")),
                }
            }))
            .build()
            .map_err(|e| NetworkError::Transport {
                url: "<client>".into(),
                detail: e.to_string(),
            })?;
        Ok(Self { client, policy })
    }

    /// The policy in force.
    #[must_use]
    pub fn policy(&self) -> &FetchPolicy {
        &self.policy
    }

    fn check_url(&self, url: &Url) -> Result<(), NetworkError> {
        match url.scheme() {
            "https" => Ok(()),
            "http" if self.policy.allow_plaintext_loopback && is_loopback(url) => Ok(()),
            scheme => Err(NetworkError::Policy {
                url: url.to_string(),
                reason: if scheme == "http" {
                    "plaintext HTTP is only allowed for loopback hosts and must be enabled explicitly"
                        .to_string()
                } else {
                    format!("unsupported scheme `{scheme}`; only https is accepted")
                },
            }),
        }
    }

    async fn attempt(
        &self,
        url: &Url,
        conditional: Option<&Conditional>,
        extra: &[(&str, String)],
    ) -> Result<FetchResponse, NetworkError> {
        let started = Instant::now();
        let mut request = self
            .client
            .get(url.as_str())
            .header("accept-encoding", "gzip");
        for (name, value) in extra {
            request = request.header(*name, value.as_str());
        }
        if let Some(cond) = conditional {
            if let Some(etag) = &cond.etag {
                request = request.header("if-none-match", etag.as_str());
            }
            if let Some(modified) = &cond.last_modified {
                request = request.header("if-modified-since", modified.as_str());
            }
        }
        debug!(url = %url, "fetching");
        let response = request.send().await.map_err(|e| classify(url, e))?;
        let status = response.status().as_u16();

        let mut headers = BTreeMap::new();
        for (name, value) in response.headers() {
            if let Ok(text) = value.to_str() {
                headers.insert(name.as_str().to_ascii_lowercase(), text.to_string());
            }
        }
        let conditional = Conditional {
            etag: headers.get("etag").cloned(),
            last_modified: headers.get("last-modified").cloned(),
        };

        if status == 304 {
            return Ok(FetchResponse {
                url: url.clone(),
                status,
                body: Vec::new(),
                conditional,
                headers,
                elapsed: started.elapsed(),
            });
        }
        if !(200..300).contains(&status) {
            return Err(NetworkError::Status {
                url: url.to_string(),
                status,
            });
        }

        let mut body = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| classify(url, e))?;
            let projected = body.len().saturating_add(chunk.len());
            if projected as u64 > self.policy.max_body_bytes {
                return Err(NetworkError::TooLarge {
                    url: url.to_string(),
                    limit: self.policy.max_body_bytes,
                });
            }
            body.extend_from_slice(&chunk);
        }

        Ok(FetchResponse {
            url: url.clone(),
            status,
            body,
            conditional,
            headers,
            elapsed: started.elapsed(),
        })
    }
}

#[async_trait]
impl Fetcher for HttpFetcher {
    async fn get(
        &self,
        url: &Url,
        conditional: Option<&Conditional>,
    ) -> Result<FetchResponse, NetworkError> {
        self.fetch(url, conditional, &[]).await
    }

    async fn get_with_headers(
        &self,
        url: &Url,
        conditional: Option<&Conditional>,
        headers: &[(&str, String)],
    ) -> Result<FetchResponse, NetworkError> {
        self.fetch(url, conditional, headers).await
    }
}

impl HttpFetcher {
    async fn fetch(
        &self,
        url: &Url,
        conditional: Option<&Conditional>,
        extra: &[(&str, String)],
    ) -> Result<FetchResponse, NetworkError> {
        self.check_url(url)?;
        let mut delay = self.policy.backoff;
        let mut last_error = None;
        for attempt in 0..=self.policy.retries {
            match self.attempt(url, conditional, extra).await {
                Ok(response) => return Ok(response),
                Err(err) if err.is_retryable() && attempt < self.policy.retries => {
                    warn!(url = %url, attempt, error = %err, "retrying fetch");
                    tokio::time::sleep(delay).await;
                    delay = delay.saturating_mul(2);
                    last_error = Some(err);
                }
                Err(err) => return Err(err),
            }
        }
        Err(last_error.unwrap_or_else(|| NetworkError::Transport {
            url: url.to_string(),
            detail: "exhausted retries".into(),
        }))
    }
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name == "localhost",
        None => false,
    }
}

fn classify(url: &Url, error: reqwest::Error) -> NetworkError {
    let text = error.to_string();
    if error.is_timeout() {
        NetworkError::Timeout {
            url: url.to_string(),
            timeout: Duration::from_secs(0),
        }
    } else if error.is_decode() {
        NetworkError::Decode {
            url: url.to_string(),
            detail: text,
        }
    } else {
        NetworkError::Transport {
            url: url.to_string(),
            detail: text,
        }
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

    fn fetcher() -> HttpFetcher {
        HttpFetcher::new(FetchPolicy {
            allow_plaintext_loopback: false,
            ..FetchPolicy::default()
        })
        .unwrap()
    }

    #[tokio::test]
    async fn refuses_plaintext_http() {
        let url = Url::parse("http://example.org/index.json").unwrap();
        let err = fetcher().get(&url, None).await.unwrap_err();
        assert!(matches!(err, NetworkError::Policy { .. }));
    }

    #[tokio::test]
    async fn refuses_loopback_http_unless_allowed() {
        let url = Url::parse("http://127.0.0.1:8080/index.json").unwrap();
        assert!(matches!(
            fetcher().get(&url, None).await,
            Err(NetworkError::Policy { .. })
        ));

        let permissive = HttpFetcher::new(FetchPolicy {
            allow_plaintext_loopback: true,
            request_timeout: Duration::from_millis(200),
            retries: 0,
            ..FetchPolicy::default()
        })
        .unwrap();
        // Nothing is listening; the important part is that policy let the request through.
        let err = permissive.get(&url, None).await.unwrap_err();
        assert!(!matches!(err, NetworkError::Policy { .. }));
    }

    #[tokio::test]
    async fn refuses_non_http_schemes() {
        let url = Url::parse("ftp://example.org/x").unwrap();
        assert!(matches!(
            fetcher().get(&url, None).await,
            Err(NetworkError::Policy { .. })
        ));
    }

    #[test]
    fn policy_defaults_are_conservative() {
        let policy = FetchPolicy::default();
        assert!(!policy.allow_plaintext_loopback);
        assert!(policy.max_body_bytes > 0);
        assert!(policy.retries <= 3);
    }

    #[test]
    fn loopback_detection() {
        for good in [
            "http://127.0.0.1:9/",
            "http://localhost:9/",
            "http://[::1]:9/",
        ] {
            assert!(is_loopback(&Url::parse(good).unwrap()), "{good}");
        }
        for bad in ["http://192.168.1.1/", "http://example.org/"] {
            assert!(!is_loopback(&Url::parse(bad).unwrap()), "{bad}");
        }
    }
}
