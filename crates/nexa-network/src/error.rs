//! Network error taxonomy.

use std::time::Duration;

/// Failures from the transport layer.
#[derive(Debug, thiserror::Error)]
pub enum NetworkError {
    /// The URL is not acceptable under policy.
    #[error("refusing to fetch `{url}`: {reason}")]
    Policy {
        /// URL that was refused.
        url: String,
        /// Why.
        reason: String,
    },

    /// The URL could not be parsed.
    #[error("invalid URL `{0}`")]
    BadUrl(String),

    /// A transport-level failure after all retries.
    #[error("network error for `{url}`: {detail}")]
    Transport {
        /// URL.
        url: String,
        /// Detail, including the last attempt.
        detail: String,
    },

    /// The request exceeded its deadline.
    #[error("request to `{url}` timed out after {timeout:?}")]
    Timeout {
        /// URL.
        url: String,
        /// Deadline.
        timeout: Duration,
    },

    /// The server returned an error status.
    #[error("`{url}` returned HTTP {status}")]
    Status {
        /// URL.
        url: String,
        /// HTTP status code.
        status: u16,
    },

    /// The response body exceeded the configured cap.
    #[error("`{url}` exceeded the {} byte download limit", limit)]
    TooLarge {
        /// URL.
        url: String,
        /// Configured limit.
        limit: u64,
    },

    /// The response could not be decoded (e.g. invalid gzip).
    #[error("could not decode response from `{url}`: {detail}")]
    Decode {
        /// URL.
        url: String,
        /// Decoder message.
        detail: String,
    },
}

impl NetworkError {
    /// Whether trying again could plausibly succeed.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Transport { .. } | Self::Timeout { .. } => true,
            Self::Status { status, .. } => *status >= 500 || *status == 429,
            Self::Policy { .. } | Self::BadUrl(_) | Self::TooLarge { .. } | Self::Decode { .. } => {
                false
            }
        }
    }
}
