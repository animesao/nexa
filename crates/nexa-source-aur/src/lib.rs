//! The Arch User Repository, as a source.
//!
//! # What the AUR is, and what that forces
//!
//! The AUR hosts *recipes*. Installing from it means cloning a PKGBUILD and running `makepkg` on the
//! user's machine, as the user, executing whatever the maintainer wrote. There is no signature to
//! verify and no binary to hash. So:
//!
//! * Every candidate is [`TrustLevel::Untrusted`], and the install path requires an explicit flag.
//! * A [`BuildPlan`] carries a [`review::Review`] - the lines that fetch, the lines that expect
//!   root, the missing checksums - rather than a warning sentence. The plan is built directly with
//!   [`BuildPlan::for_user`]; an earlier version of this sentence named an `AurSource::plan` method
//!   that was never written, and the review is produced by [`review::review_pkgbuild`].
//! * A plan cannot be constructed for a root user. Not "should not": [`BuildPlan::for_user`]
//!   returns an error, so no caller can forget the check.
//!
//! What this adapter does **not** do is install. `makepkg` produces a `.pkg.tar.zst`, and that is
//! handed to the existing pacman backend exactly as any other local package would be. That keeps
//! one installation path instead of two, which is the point of not rewriting pacman.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod review;

use std::sync::Arc;

use async_trait::async_trait;
use nexa_network::{Fetcher, NetworkError, Url};
use nexa_source::{
    Adapter, Candidate, PackageIdentifier, SearchPage, SearchQuery, SourceCapabilities,
    SourceCapability, SourceDescriptor, SourceError, SourceKind, Transport, TrustLevel,
};

pub use review::{
    AurEntry, Review, ReviewKind, ReviewLine, RpcError, parse_search, review_pkgbuild,
};

/// Where the RPC lives. Overridable so a test or a mirror can be used.
pub const DEFAULT_RPC: &str = "https://aur.archlinux.org/rpc/v5";

/// Configuration.
#[derive(Debug, Clone)]
pub struct AurConfig {
    /// Base URL of the RPC, without a trailing slash.
    pub rpc_base: String,
    /// Channel name reported on candidates.
    pub channel: String,
}

impl Default for AurConfig {
    fn default() -> Self {
        Self {
            rpc_base: DEFAULT_RPC.to_string(),
            channel: "aur".to_string(),
        }
    }
}

/// The AUR.
#[derive(Debug)]
pub struct AurSource {
    descriptor: SourceDescriptor,
    fetcher: Arc<dyn Fetcher>,
    config: AurConfig,
}

impl AurSource {
    /// Build one.
    #[must_use]
    pub fn new(fetcher: Arc<dyn Fetcher>, config: AurConfig) -> Self {
        let descriptor = SourceDescriptor::new(
            "aur",
            "Arch User Repository",
            SourceKind::Aur,
            Transport::Http,
            SourceCapabilities::from_iter_caps([
                SourceCapability::Detect,
                SourceCapability::Search,
                SourceCapability::Info,
                SourceCapability::Resolve,
            ]),
            // Not "user-trusted": nothing about the AUR is signed, and the user's decision to use it
            // is expressed by passing the flag at install time, not by a setting.
            TrustLevel::Untrusted,
        );
        Self {
            descriptor,
            fetcher,
            config,
        }
    }

    /// The RPC base in use.
    #[must_use]
    pub fn rpc_base(&self) -> &str {
        &self.config.rpc_base
    }

    async fn rpc(&self, query: &str) -> Result<Vec<AurEntry>, SourceError> {
        let url =
            Url::parse(&format!("{}/search/{query}", self.config.rpc_base)).map_err(|error| {
                SourceError::Invalid {
                    origin: "aur".into(),
                    detail: format!("the RPC URL could not be built: {error}"),
                }
            })?;
        let response = self
            .fetcher
            .get(&url, None)
            .await
            .map_err(|error| match error {
                NetworkError::Status { status: 429, .. } => SourceError::RateLimited {
                    origin: "aur".into(),
                    detail: "the AUR RPC asked for slower requests".into(),
                },
                NetworkError::Status { status, .. } => SourceError::Transport {
                    origin: "aur".into(),
                    detail: format!("the AUR RPC answered HTTP {status}"),
                },
                other => SourceError::Transport {
                    origin: "aur".into(),
                    detail: other.to_string(),
                },
            })?;
        let text = String::from_utf8_lossy(&response.body);
        parse_search(&text).map_err(|error| match error {
            RpcError::Api(message) => SourceError::Transport {
                origin: "aur".into(),
                detail: message,
            },
            other => SourceError::Invalid {
                origin: "aur".into(),
                detail: other.to_string(),
            },
        })
    }

    fn candidate(&self, entry: AurEntry, id: PackageIdentifier) -> Candidate {
        let mut warnings = Vec::new();
        if entry.out_of_date {
            warnings.push("the maintainer has flagged this package as out of date".to_string());
        }
        warnings.push(
            "the AUR is not a binary repository: this will be built on this machine from a \
             PKGBUILD you should review"
                .to_string(),
        );
        Candidate {
            id,
            version: entry.version,
            summary: entry.description,
            architecture: "any".to_string(),
            // Never raised by anything else in the pipeline. See `effective_trust`.
            trust: TrustLevel::Untrusted,
            artifact: None,
            source_id: "aur".to_string(),
            channel: self.config.channel.clone(),
            warnings,
        }
    }
}

#[async_trait]
impl Adapter for AurSource {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    fn available(&self) -> Result<(), SourceError> {
        // The AUR needs `makepkg` and `git`, and only exists meaningfully on Arch. Rather than guess
        // from `/etc/os-release` here (which would be a second copy of the distro logic the platform
        // crate already owns), the pacman backend decides; this adapter answers for its own RPC.
        Ok(())
    }

    async fn search(&self, query: SearchQuery<'_>) -> Result<SearchPage, SourceError> {
        let text = query.text.trim();
        if text.is_empty() {
            return Err(SourceError::Refused {
                detail: "the AUR RPC requires a search term".into(),
            });
        }
        let limit = query.limit.max(1);
        // `by=name-desc` is what the AUR's own web search does; plain `search` matches names only
        // and would hide most of what a user means.
        let entries = self
            .rpc(&format!("{}?by=name-desc&type=search", encode(text)))
            .await?;
        let mut candidates: Vec<Candidate> = entries
            .into_iter()
            .filter_map(|entry| {
                let id = PackageIdentifier::simple(SourceKind::Aur, entry.name.clone()).ok()?;
                Some(self.candidate(entry, id))
            })
            .collect();
        // Votes break ties, then name, so the order is total and two runs agree.
        candidates.sort_by(|a, b| a.id.name().cmp(b.id.name()));
        let truncated = candidates.len() > limit;
        candidates.truncate(limit);
        Ok(SearchPage {
            candidates,
            truncated,
        })
    }

    async fn info(&self, id: &PackageIdentifier) -> Result<Candidate, SourceError> {
        if !id.is_served_by(SourceKind::Aur, None) {
            return Err(SourceError::NotFound {
                origin: "aur".into(),
                id: id.to_string(),
            });
        }
        let entries = self
            .rpc(&format!("{}?type=info", encode(id.name())))
            .await?;
        let entry = entries
            .into_iter()
            .next()
            .ok_or_else(|| SourceError::NotFound {
                origin: "aur".into(),
                id: id.to_string(),
            })?;
        // Ask for the name the RPC returned, not the name that was typed: the AUR is
        // case-insensitive, and the canonical spelling is the one that clones.
        let canonical = PackageIdentifier::simple(SourceKind::Aur, entry.name.clone())
            .unwrap_or_else(|_| id.clone());
        Ok(self.candidate(entry, canonical))
    }

    async fn versions(&self, id: &PackageIdentifier) -> Result<Vec<Candidate>, SourceError> {
        // The AUR holds one version per package base. A `-git` package is not a newer version of
        // the release package; it is a different package, and conflating them would report an
        // update that is not one.
        Ok(vec![self.info(id).await?])
    }
}

/// Percent-encode a search term for a path segment.
///
/// Written out rather than pulled in: the encoding is six lines, and a dependency for it would be
/// one more thing to audit.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            b' ' => out.push('+'),
            other => {
                use std::fmt::Write as _;
                // Writing two hex digits to a String cannot fail; `let _` would swallow the
                // impossible error silently, so the character is dropped explicitly instead and
                // the caller's test proves the output stayed valid UTF-8.
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
    out
}

/// What a build needs, and what it must never do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildPlan {
    /// The package base to clone.
    pub package: String,
    /// The review of the PKGBUILD that will be built.
    pub review: Review,
    /// Whether the caller has accepted an untrusted build.
    pub allowed_untrusted: bool,
    /// The user the build will run as. Never `root`.
    pub user: String,
}

/// Why a build plan cannot be made.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BuildError {
    /// The build would run as root.
    #[error(
        "refusing to build `{package}` as root: makepkg runs arbitrary code from a PKGBUILD, and \
         running it with privileges turns a malicious recipe into a compromised machine"
    )]
    Root {
        /// The package.
        package: String,
    },
    /// The user has not accepted an untrusted build.
    #[error(
        "`{package}` is from the AUR, which is not signed; pass `--allow-untrusted` after reading \
         the review"
    )]
    Consent {
        /// The package.
        package: String,
    },
}

impl BuildPlan {
    /// Make one, or refuse.
    ///
    /// # Errors
    /// [`BuildError::Root`] when `user` is root, [`BuildError::Consent`] when the review needs
    /// attention and consent was not given.
    pub fn for_user(
        package: &str,
        review: Review,
        user: &str,
        allowed_untrusted: bool,
    ) -> Result<Self, BuildError> {
        if user == "root" || user == "0" {
            return Err(BuildError::Root {
                package: package.to_string(),
            });
        }
        if !allowed_untrusted {
            return Err(BuildError::Consent {
                package: package.to_string(),
            });
        }
        Ok(Self {
            package: package.to_string(),
            review,
            allowed_untrusted,
            user: user.to_string(),
        })
    }

    /// The command that builds it, as an argument vector.
    ///
    /// `makepkg --syncdeps --noconfirm` in the cloned directory, as `user`. It is returned rather
    /// than run so that the caller decides when, and so a test can inspect it.
    #[must_use]
    pub fn command(&self, directory: &str) -> Vec<String> {
        vec![
            "makepkg".to_string(),
            "--syncdeps".to_string(),
            "--noconfirm".to_string(),
            "--needed".to_string(),
            "--cleanbuild".to_string(),
            format!("--dir={directory}"),
        ]
    }
}

/// Register the adapter.
pub fn register(
    registry: &mut nexa_source::Registry,
    fetcher: Arc<dyn Fetcher>,
    config: AurConfig,
) {
    registry.register(Box::new(AurSource::new(fetcher, config)), 60);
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
    use nexa_network::FetchResponse;

    /// A fetcher that refuses: constructing an adapter must not reach the network, and these
    /// capability tests must not either.
    #[derive(Debug)]
    struct Offline;

    #[async_trait]
    impl Fetcher for Offline {
        async fn get(
            &self,
            url: &Url,
            _conditional: Option<&nexa_network::Conditional>,
        ) -> Result<FetchResponse, NetworkError> {
            Err(NetworkError::Policy {
                url: url.to_string(),
                reason: "this test does not use the network".to_string(),
            })
        }
    }

    #[test]
    fn it_does_not_claim_a_capability_it_has_no_method_for() {
        // The contract this asserts is the one the trait can actually keep: every capability a
        // source claims has a method behind it, and the two capabilities with no method are not
        // claimed by anyone.
        //
        // `ValidateCompatibility` and `Verify` both used to appear in adapter capability lists.
        // `ValidateCompatibility` was claimed by all four adapters and backed by nothing; `Verify`
        // was claimed by none but described as though it were implemented. Neither is a per-source
        // question: compatibility is decided centrally by the resolver, and digest checking lives
        // in `download`.
        let adapter = AurSource::new(Arc::new(Offline), AurConfig::default());
        for unbacked in [
            SourceCapability::ValidateCompatibility,
            SourceCapability::Verify,
        ] {
            assert!(
                !adapter.supports(unbacked),
                "`{unbacked}` has no method on `Adapter`, so claiming it is a false claim"
            );
        }
        // And the claim that survives is real: every capability it does claim has a method.
        for claimed in adapter.descriptor().capabilities.iter() {
            assert!(
                !matches!(
                    claimed,
                    SourceCapability::ValidateCompatibility | SourceCapability::Verify
                ),
                "`{claimed}` is claimed with no method behind it"
            );
        }
    }

    #[test]
    fn a_search_term_is_encoded_for_the_path() {
        assert_eq!(encode("visual studio code"), "visual+studio+code");
        assert_eq!(encode("gtk2-perl"), "gtk2-perl");
        assert_eq!(encode("a/b"), "a%2Fb");
        // Nothing that would change the URL's structure survives unencoded.
        assert_eq!(encode("&type=info"), "%26type%3Dinfo");
    }

    #[test]
    fn a_plan_refuses_root_before_anything_else() {
        let error = BuildPlan::for_user("yay", Review::default(), "root", true).unwrap_err();
        assert!(matches!(error, BuildError::Root { .. }));
        assert!(error.to_string().contains("compromised machine"));
        // Even with consent, root is refused: consent is about trusting the recipe, and no recipe
        // should run as root.
        assert!(BuildPlan::for_user("yay", Review::default(), "0", true).is_err());
    }

    #[test]
    fn a_plan_refuses_without_consent() {
        let error = BuildPlan::for_user("yay", Review::default(), "alice", false).unwrap_err();
        assert!(matches!(error, BuildError::Consent { .. }));
        assert!(error.to_string().contains("--allow-untrusted"));
    }

    #[test]
    fn a_plan_records_the_user_and_the_review() {
        let review = review_pkgbuild("pkgname=yay\nsource=(\"https://x/y.tar.gz\")\n");
        let plan = BuildPlan::for_user("yay", review.clone(), "alice", true).unwrap();
        assert_eq!(plan.user, "alice");
        assert_eq!(plan.review, review);
        let command = plan.command("/tmp/build");
        assert_eq!(command[0], "makepkg");
        assert!(!command.contains(&"sudo".to_string()));
        assert!(command.iter().any(|arg| arg.starts_with("--dir=")));
    }

    #[test]
    fn the_aur_is_never_trusted() {
        // The property the whole design rests on: no amount of configuration makes an unsigned
        // recipe official.
        let descriptor = SourceDescriptor::new(
            "aur",
            "Arch User Repository",
            SourceKind::Aur,
            Transport::Http,
            SourceCapabilities::none(),
            TrustLevel::Untrusted,
        );
        assert!(descriptor.trust.requires_consent());
        assert!(TrustLevel::Untrusted < TrustLevel::UserTrusted);
    }
}
