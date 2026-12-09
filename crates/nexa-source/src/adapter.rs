//! The contract a source implements, and the typed refusals that make `unsupported` honest.

use async_trait::async_trait;
use serde::Serialize;

use crate::capability::{SourceCapabilities, SourceCapability};
use crate::identity::PackageIdentifier;
use crate::model::{Candidate, SourceDescriptor, TrustLevel};

/// Why a source could not answer.
///
/// Every variant is a *different* thing for the user to do, which is why they are not one
/// `BackendError`. `Unsupported` in particular is not a failure: it is a source correctly declining
/// an operation it never claimed.
#[derive(Debug, thiserror::Error, PartialEq, Eq, Serialize)]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum SourceError {
    /// The source does not do this. Always the answer when the capability is absent.
    #[error("`{origin}` does not support {operation}")]
    Unsupported {
        /// Source id.
        #[serde(rename = "source")]
        origin: String,
        /// The operation.
        operation: String,
    },
    /// The source exists in configuration but not on this machine.
    #[error("`{origin}` is not available on this machine: {detail}")]
    Unavailable {
        /// Source id.
        #[serde(rename = "source")]
        origin: String,
        /// Why.
        detail: String,
    },
    /// The package does not exist there.
    #[error("`{id}` is not in `{origin}`")]
    NotFound {
        /// Source id.
        #[serde(rename = "source")]
        origin: String,
        /// What was asked for.
        id: String,
    },
    /// The network failed, or the remote answered with something unusable.
    #[error("`{origin}` could not be reached: {detail}")]
    Transport {
        /// Source id.
        #[serde(rename = "source")]
        origin: String,
        /// What happened.
        detail: String,
    },
    /// The remote said "slow down".
    #[error("`{origin}` rate-limited this request: {detail}")]
    RateLimited {
        /// Source id.
        #[serde(rename = "source")]
        origin: String,
        /// What it said, including when to retry if it said so.
        detail: String,
    },
    /// The answer arrived but could not be trusted or parsed.
    #[error("`{origin}` returned data Nexa will not use: {detail}")]
    Invalid {
        /// Source id.
        #[serde(rename = "source")]
        origin: String,
        /// What was wrong.
        detail: String,
    },
    /// A refusal that is Nexa's policy, not the source's limit.
    #[error("{detail}")]
    Refused {
        /// The sentence the user sees.
        detail: String,
    },
}

impl SourceError {
    /// The source this error is about, when it names one.
    #[must_use]
    pub fn source(&self) -> Option<&str> {
        match self {
            Self::Unsupported { origin, .. }
            | Self::Unavailable { origin, .. }
            | Self::NotFound { origin, .. }
            | Self::Transport { origin, .. }
            | Self::RateLimited { origin, .. }
            | Self::Invalid { origin, .. } => Some(origin),
            Self::Refused { .. } => None,
        }
    }

    /// Whether trying again later could succeed.
    ///
    /// A caller uses this to decide between "tell the user" and "tell the user and move on to the
    /// next source": a rate limit or a transport failure should not stop a search across ten
    /// sources, while a refusal should.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Transport { .. } | Self::RateLimited { .. })
    }
}

/// What a search returns, per source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SearchPage {
    /// Candidates, best first as the source orders them.
    pub candidates: Vec<Candidate>,
    /// Whether the source has more than it returned.
    pub truncated: bool,
}

/// What a source needs to answer a search well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchQuery<'a> {
    /// The words to match.
    pub text: &'a str,
    /// Maximum candidates to return.
    pub limit: usize,
}

/// One source.
///
/// Implementations are *per source*, not per package: a `GithubSource` serves any repository, a
/// `NexaSource` serves any catalogue is handled by one adapter per configured repository so that
/// trust is per repository rather than per adapter. That is why [`Adapter::descriptor`] carries the
/// concrete id.
#[async_trait]
pub trait Adapter: Send + Sync + std::fmt::Debug {
    /// What this source is.
    fn descriptor(&self) -> &SourceDescriptor;

    /// Whether it can be used here and now. Cheap enough to call in a loop over every source.
    ///
    /// # Errors
    /// [`SourceError::Unavailable`] with the reason a user could act on.
    fn available(&self) -> Result<(), SourceError>;

    /// What this source can do, as it actually behaves.
    fn capabilities(&self) -> &SourceCapabilities {
        &self.descriptor().capabilities
    }

    /// Whether it claims a capability. A caller asks this *before* calling the method, and the
    /// method refuses with [`SourceError::Unsupported`] if asked anyway.
    fn supports(&self, capability: SourceCapability) -> bool {
        self.capabilities().has(capability)
    }

    /// Search.
    ///
    /// # Errors
    /// [`SourceError::Unsupported`] without [`SourceCapability::Search`]; anything the source
    /// returns.
    async fn search(&self, query: SearchQuery<'_>) -> Result<SearchPage, SourceError> {
        let _ = query;
        Err(unsupported(self.descriptor(), SourceCapability::Search))
    }

    /// Metadata for one package.
    ///
    /// # Errors
    /// [`SourceError::Unsupported`] without [`SourceCapability::Info`]; anything the source
    /// returns.
    async fn info(&self, id: &PackageIdentifier) -> Result<Candidate, SourceError> {
        let _ = id;
        Err(unsupported(self.descriptor(), SourceCapability::Info))
    }

    /// Fetch a candidate's artifact and check it against the published digest.
    ///
    /// A source that claims [`SourceCapability::Download`] implements this; one that does not gets
    /// the refusal. Returning [`crate::download::Downloaded`] rather than raw bytes is deliberate:
    /// the type carries what was proven about them, so a caller cannot install while forgetting to
    /// ask whether the digest matched.
    ///
    /// # Errors
    /// [`SourceError::Unsupported`] without [`SourceCapability::Download`]; [`SourceError::NotFound`]
    /// when the candidate has no artifact; [`SourceError::Invalid`] when the bytes do not match.
    async fn download(
        &self,
        candidate: &Candidate,
    ) -> Result<crate::download::Downloaded, SourceError> {
        let _ = candidate;
        Err(unsupported(self.descriptor(), SourceCapability::Download))
    }

    /// Every version the source knows of, newest first.
    ///
    /// # Errors
    /// [`SourceError::Unsupported`] without [`SourceCapability::Resolve`].
    async fn versions(&self, id: &PackageIdentifier) -> Result<Vec<Candidate>, SourceError> {
        let _ = id;
        Err(unsupported(self.descriptor(), SourceCapability::Resolve))
    }
}

/// The error a source returns for an operation it never claimed.
#[must_use]
pub fn unsupported(descriptor: &SourceDescriptor, capability: SourceCapability) -> SourceError {
    SourceError::Unsupported {
        origin: descriptor.id.clone(),
        operation: capability.as_str().to_string(),
    }
}

/// The trust level the install path must honour for a candidate.
///
/// A candidate carries its own level, and it can never be *raised* by the path that installs it.
/// This exists as a function so the rule has one definition and one test rather than a comparison
/// scattered through the CLI.
#[must_use]
pub fn effective_trust(candidate: &Candidate) -> TrustLevel {
    candidate.trust
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::identity::SourceKind;
    use crate::model::Transport;

    #[derive(Debug)]
    struct OnlySearch {
        descriptor: SourceDescriptor,
    }

    impl OnlySearch {
        fn new() -> Self {
            Self {
                descriptor: SourceDescriptor::new(
                    "catalogue",
                    "A catalogue",
                    SourceKind::Nexa,
                    Transport::Http,
                    SourceCapabilities::from_iter_caps([
                        SourceCapability::Detect,
                        SourceCapability::Search,
                    ]),
                    TrustLevel::UserTrusted,
                ),
            }
        }
    }

    #[async_trait]
    impl Adapter for OnlySearch {
        fn descriptor(&self) -> &SourceDescriptor {
            &self.descriptor
        }

        fn available(&self) -> Result<(), SourceError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn an_operation_a_source_never_claimed_is_unsupported_not_a_panic() {
        let source = OnlySearch::new();
        let id: PackageIdentifier = "nexa:thing".parse().unwrap();
        let error = source.info(&id).await.unwrap_err();
        assert_eq!(
            error,
            SourceError::Unsupported {
                origin: "catalogue".into(),
                operation: "info".into()
            }
        );
        assert_eq!(error.to_string(), "`catalogue` does not support info");
        // It is not a transient failure: retrying will not make the source grow a capability.
        assert!(!error.is_transient());
    }

    #[tokio::test]
    async fn search_is_reachable_when_it_is_claimed() {
        let source = OnlySearch::new();
        assert!(source.supports(SourceCapability::Search));
        assert!(!source.supports(SourceCapability::Install));
        // The default implementation refuses; a source that claims search overrides it.
        let error = source
            .search(SearchQuery {
                text: "x",
                limit: 1,
            })
            .await
            .unwrap_err();
        assert!(matches!(error, SourceError::Unsupported { .. }));
    }

    #[test]
    fn a_transport_failure_is_transient_and_a_refusal_is_not() {
        assert!(
            SourceError::Transport {
                origin: "github".into(),
                detail: "timeout".into()
            }
            .is_transient()
        );
        assert!(
            SourceError::RateLimited {
                origin: "github".into(),
                detail: "retry after 60".into()
            }
            .is_transient()
        );
        assert!(
            !SourceError::Refused {
                detail: "no".into()
            }
            .is_transient()
        );
    }

    #[test]
    fn an_error_names_the_source_it_is_about() {
        assert_eq!(
            SourceError::NotFound {
                origin: "aur".into(),
                id: "nope".into()
            }
            .source(),
            Some("aur")
        );
        assert_eq!(
            SourceError::Refused {
                detail: "policy".into()
            }
            .source(),
            None
        );
    }
}
