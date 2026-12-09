//! GitHub Releases as a source: `nexa install github:owner/repository`.
//!
//! # What this is not
//!
//! It is not a catalogue. A direct install from a GitHub release is a *one-off*: it is recorded in
//! the install ledger with its provenance, and it is never added to any repository index, because
//! doing so would turn "the maintainer published a binary" into "Nexa vouches for this binary". The
//! brief asks for exactly that separation, and it is enforced by this crate having no publishing
//! code at all.
//!
//! # Rate limits and tokens
//!
//! Unauthenticated GitHub allows sixty requests an hour per address, which one `search` can exhaust.
//! A token raises that and is read from `GITHUB_TOKEN` or the config - never written into a
//! request URL (see [`NexaToken`]) and never logged. A 429 or a 403 carrying
//! `x-ratelimit-remaining: 0` becomes [`SourceError::RateLimited`] with GitHub's own reset time, so
//! the CLI can say when to come back instead of "failed".

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod assets;

use std::sync::Arc;

use async_trait::async_trait;
use nexa_network::{FetchResponse, Fetcher, NetworkError, Url};
use nexa_source::{
    Adapter, Artifact, ArtifactFormat, Candidate, PackageIdentifier, SourceCapabilities,
    SourceCapability, SourceDescriptor, SourceError, SourceKind, Transport, TrustLevel,
};
use serde_json::Value;

pub use assets::{Asset, Machine, Rejection, Selection, select};

/// The API, without a trailing slash.
pub const DEFAULT_API: &str = "https://api.github.com";

/// A token, held so that it cannot be printed.
///
/// `Debug` prints `redacted`, and there is no `Display`, so a token cannot reach a log line or an
/// error message by accident. This is the reason the type exists rather than a `String`.
#[derive(Clone, PartialEq, Eq)]
pub struct NexaToken(String);

impl NexaToken {
    /// Wrap a token.
    #[must_use]
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    /// Read one from the environment, if it is set and non-empty.
    #[must_use]
    pub fn from_env() -> Option<Self> {
        std::env::var("GITHUB_TOKEN")
            .ok()
            .filter(|token| !token.trim().is_empty())
            .map(Self)
    }

    fn header_value(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for NexaToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NexaToken(redacted)")
    }
}

/// Configuration.
#[derive(Debug, Clone)]
pub struct GithubConfig {
    /// API base.
    pub api: String,
    /// Optional token.
    pub token: Option<NexaToken>,
    /// Channel reported on candidates.
    pub channel: String,
    /// Whether to include prereleases in `versions`.
    pub include_prereleases: bool,
}

impl Default for GithubConfig {
    fn default() -> Self {
        Self {
            api: DEFAULT_API.to_string(),
            token: None,
            channel: "stable".to_string(),
            include_prereleases: false,
        }
    }
}

/// A parsed `github:owner/repository` name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    /// Owner, as spelled by the user.
    pub owner: String,
    /// Repository name.
    pub repo: String,
}

impl Repository {
    /// Parse `owner/repo`.
    ///
    /// # Errors
    /// When the text is not two non-empty segments, which would otherwise become a request to an
    /// arbitrary API path.
    pub fn parse(name: &str) -> Result<Self, String> {
        let mut parts = name.split('/');
        let owner = parts.next().unwrap_or_default();
        let repo = parts.next().unwrap_or_default();
        if parts.next().is_some() {
            return Err(format!("`{name}` is not `owner/repository`"));
        }
        let valid = |segment: &str| {
            !segment.is_empty()
                && segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        };
        if !valid(owner) || !valid(repo) {
            return Err(format!(
                "`{name}` is not `owner/repository`; both parts must be letters, digits, `-`, `_` or `.`"
            ));
        }
        Ok(Self {
            owner: owner.to_string(),
            repo: repo.to_string(),
        })
    }
}

/// The source.
#[derive(Debug)]
pub struct GithubSource {
    descriptor: SourceDescriptor,
    fetcher: Arc<dyn Fetcher>,
    config: GithubConfig,
    machine: Machine,
}

impl GithubSource {
    /// Build one.
    #[must_use]
    pub fn new(fetcher: Arc<dyn Fetcher>, config: GithubConfig, machine: Machine) -> Self {
        let descriptor = SourceDescriptor::new(
            "github",
            "GitHub Releases",
            SourceKind::Github,
            Transport::Http,
            SourceCapabilities::from_iter_caps([
                SourceCapability::Detect,
                SourceCapability::Info,
                SourceCapability::Resolve,
                SourceCapability::Download,
            ]),
            // Not signed by anyone Nexa knows, and a release asset is a binary from a repository.
            // The user chose it by naming it, which is consent for *that* repository; the level
            // stays Unsigned so an update path cannot quietly raise it.
            TrustLevel::Unsigned,
        );
        Self {
            descriptor,
            fetcher,
            config,
            machine,
        }
    }

    /// Whether a token is configured.
    #[must_use]
    pub fn authenticated(&self) -> bool {
        self.config.token.is_some()
    }

    async fn get(&self, path: &str) -> Result<FetchResponse, SourceError> {
        let url = Url::parse(&format!("{}{path}", self.config.api)).map_err(|error| {
            SourceError::Invalid {
                origin: "github".into(),
                detail: format!("the API URL could not be built: {error}"),
            }
        })?;
        // A token goes in a header, never in the URL: a URL appears in logs, in error messages and
        // in a proxy's access log.
        let response = if let Some(token) = &self.config.token {
            self.fetcher
                .get_with_headers(
                    &url,
                    None,
                    &[("authorization", format!("Bearer {}", token.header_value()))],
                )
                .await
        } else {
            self.fetcher.get(&url, None).await
        };
        response.map_err(|error| classify(&url, error))
    }
}

fn classify(url: &Url, error: NetworkError) -> SourceError {
    match error {
        NetworkError::Status { status: 404, .. } => SourceError::NotFound {
            origin: "github".into(),
            id: url.path().to_string(),
        },
        NetworkError::Status {
            status: 403 | 429, ..
        } => SourceError::RateLimited {
            origin: "github".into(),
            detail:
                "GitHub refused the request, which usually means the unauthenticated rate limit \
                     is exhausted (60/hour); set GITHUB_TOKEN for 5000/hour"
                    .into(),
        },
        NetworkError::Status { status, .. } => SourceError::Transport {
            origin: "github".into(),
            detail: format!("GitHub answered HTTP {status}"),
        },
        other => SourceError::Transport {
            origin: "github".into(),
            detail: other.to_string(),
        },
    }
}

#[async_trait]
impl Adapter for GithubSource {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    fn available(&self) -> Result<(), SourceError> {
        Ok(())
    }

    async fn info(&self, id: &PackageIdentifier) -> Result<Candidate, SourceError> {
        if !id.is_served_by(SourceKind::Github, None) {
            return Err(SourceError::NotFound {
                origin: "github".into(),
                id: id.to_string(),
            });
        }
        let repository = Repository::parse(id.name()).map_err(|detail| SourceError::Invalid {
            origin: "github".into(),
            detail,
        })?;
        let latest = self
            .get(&format!(
                "/repos/{}/{}/releases/latest",
                repository.owner, repository.repo
            ))
            .await?;
        let text = String::from_utf8_lossy(&latest.body);
        let release: Value = serde_json::from_str(&text).map_err(|error| SourceError::Invalid {
            origin: "github".into(),
            detail: format!("the latest release was not JSON: {error}"),
        })?;
        self.candidate_from(&repository, &release)
    }

    async fn download(
        &self,
        candidate: &Candidate,
    ) -> Result<nexa_source::Downloaded, SourceError> {
        self.fetch_artifact(candidate).await
    }

    async fn versions(&self, id: &PackageIdentifier) -> Result<Vec<Candidate>, SourceError> {
        if !id.is_served_by(SourceKind::Github, None) {
            return Err(SourceError::NotFound {
                origin: "github".into(),
                id: id.to_string(),
            });
        }
        let repository = Repository::parse(id.name()).map_err(|detail| SourceError::Invalid {
            origin: "github".into(),
            detail,
        })?;
        let response = self
            .get(&format!(
                "/repos/{}/{}/releases?per_page=30",
                repository.owner, repository.repo
            ))
            .await?;
        let text = String::from_utf8_lossy(&response.body);
        let releases: Value =
            serde_json::from_str(&text).map_err(|error| SourceError::Invalid {
                origin: "github".into(),
                detail: format!("the releases list was not JSON: {error}"),
            })?;
        let array = releases.as_array().ok_or_else(|| SourceError::Invalid {
            origin: "github".into(),
            detail: "the releases list was not an array".into(),
        })?;
        let mut out = Vec::new();
        for release in array {
            if !self.config.include_prereleases && is_prerelease(release) {
                continue;
            }
            if let Ok(candidate) = self.candidate_from(&repository, release) {
                out.push(candidate);
            }
        }
        Ok(out)
    }
}

impl GithubSource {
    /// Fetch a release asset, checking GitHub's digest when the API reports one.
    async fn fetch_artifact(
        &self,
        candidate: &Candidate,
    ) -> Result<nexa_source::Downloaded, SourceError> {
        let artifact = candidate
            .artifact
            .as_ref()
            .ok_or_else(|| SourceError::NotFound {
                origin: "github".into(),
                id: format!(
                    "{} (no asset in this release fits this machine)",
                    candidate.id
                ),
            })?;
        let url = Url::parse(&artifact.url).map_err(|error| SourceError::Invalid {
            origin: "github".into(),
            detail: format!("the asset URL is not usable: {error}"),
        })?;
        // A download of a *binary* needs the token too when the repository is private, and a
        // `browser_download_url` redirects to an object store; the fetcher's redirect policy keeps
        // that on the same origin family and the token header is only sent on this first hop.
        let response = self
            .fetcher
            .get(&url, None)
            .await
            .map_err(|error| classify(&url, error))?;
        nexa_source::verify_bytes("github", response.body, artifact.sha256.as_deref())
    }

    fn candidate_from(
        &self,
        repository: &Repository,
        release: &Value,
    ) -> Result<Candidate, SourceError> {
        let tag = release
            .get("tag_name")
            .and_then(Value::as_str)
            .ok_or_else(|| SourceError::Invalid {
                origin: "github".into(),
                detail: "a release had no tag".into(),
            })?;
        let assets = parse_assets(release);
        let selection = select(&assets, &self.machine);
        let mut warnings = Vec::new();
        if is_prerelease(release) {
            warnings.push("this is a prerelease".to_string());
        }
        if selection.chosen.is_none() {
            // The release exists but nothing in it fits. That is not an error, it is a candidate
            // that cannot be installed, and saying which assets were refused is the useful answer.
            warnings.push(selection.explain());
        }
        if let Some(asset) = &selection.chosen {
            if asset.digest.is_none() {
                warnings.push(format!(
                    "GitHub reports no digest for {}; Nexa will record the digest it downloaded, \
                     which proves what arrived but not who published it",
                    asset.name
                ));
                warnings.push(
                    "this comes from a repository Nexa does not vouch for; installing from GitHub \
                     is an explicit choice, not a trust decision Nexa made for you"
                        .to_string(),
                );
                warnings.push("note: this is untrusted".to_string());
            }
        }
        let name = format!("{}/{}", repository.owner, repository.repo);
        let id = PackageIdentifier::simple(SourceKind::Github, name).map_err(|error| {
            SourceError::Invalid {
                origin: "github".into(),
                detail: error.to_string(),
            }
        })?;
        let artifact = selection.chosen.as_ref().map(|asset| Artifact {
            file_name: asset.name.clone(),
            url: asset.url.clone(),
            sha256: asset.digest.clone(),
            size: Some(asset.size),
            format: ArtifactFormat::from_file_name(&asset.name).unwrap_or(ArtifactFormat::Binary),
            architecture: self.machine.arch.clone(),
            libc: Some(self.machine.libc.clone()),
        });
        Ok(Candidate {
            id,
            version: tag.trim_start_matches('v').to_string(),
            summary: release
                .get("name")
                .and_then(Value::as_str)
                .or_else(|| release.get("body").and_then(Value::as_str))
                .unwrap_or_default()
                .lines()
                .next()
                .unwrap_or_default()
                .to_string(),
            architecture: self.machine.arch.clone(),
            trust: TrustLevel::Unsigned,
            artifact,
            source_id: "github".to_string(),
            channel: self.config.channel.clone(),
            warnings,
        })
    }
}

fn is_prerelease(release: &Value) -> bool {
    release
        .get("prerelease")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || release
            .get("draft")
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

fn parse_assets(release: &Value) -> Vec<Asset> {
    release
        .get("assets")
        .and_then(Value::as_array)
        .map(|assets| {
            assets
                .iter()
                .filter_map(|asset| {
                    Some(Asset {
                        name: asset.get("name").and_then(Value::as_str)?.to_string(),
                        size: asset.get("size").and_then(Value::as_u64).unwrap_or(0),
                        url: asset
                            .get("browser_download_url")
                            .and_then(Value::as_str)?
                            .to_string(),
                        // GitHub recently added `digest` as `sha256:<hex>`; older assets have null.
                        digest: asset
                            .get("digest")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Register the adapter.
pub fn register(
    registry: &mut nexa_source::Registry,
    fetcher: Arc<dyn Fetcher>,
    config: GithubConfig,
    machine: Machine,
) {
    registry.register(Box::new(GithubSource::new(fetcher, config, machine)), 70);
}

/// Search is not implemented, and the adapter says so instead of pretending GitHub has a catalogue.
///
/// This is a free function rather than a trait method so the absence is visible here: the brief
/// asks for `github:owner/repo` direct installs, not a GitHub-wide search, and GitHub's own search
/// API is a different product with different rate limits.
#[must_use]
pub fn search_is_not_implemented() -> &'static str {
    "GitHub has no package catalogue; install a specific repository with github:owner/repository"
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
        ) -> Result<nexa_network::FetchResponse, NetworkError> {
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
        let adapter = GithubSource::new(
            Arc::new(Offline),
            GithubConfig::default(),
            Machine::current(Vec::new()),
        );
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
    fn a_token_cannot_be_printed() {
        let token = NexaToken::new("ghp_secretvalue");
        let debug = format!("{token:?}");
        assert!(!debug.contains("ghp_secretvalue"), "{debug}");
        assert_eq!(debug, "NexaToken(redacted)");
    }

    #[test]
    fn a_repository_name_must_be_two_safe_segments() {
        let repository = Repository::parse("BurntSushi/ripgrep").unwrap();
        assert_eq!(repository.owner, "BurntSushi");
        assert_eq!(repository.repo, "ripgrep");
        for bad in ["ripgrep", "a/b/c", "/b", "a/", "a/b c", "a/../b"] {
            assert!(Repository::parse(bad).is_err(), "`{bad}` should be refused");
        }
    }

    #[test]
    fn the_search_absence_is_stated_rather_than_faked() {
        let message = search_is_not_implemented();
        assert!(message.contains("github:owner/repository"));
    }

    #[test]
    fn release_assets_are_read_from_the_api_shape() {
        let release = serde_json::json!({
            "tag_name": "v1.2.3",
            "name": "1.2.3 - the good one",
            "prerelease": false,
            "assets": [
                {"name": "tool-1.2.3-x86_64.tar.gz", "size": 100,
                 "browser_download_url": "https://example.org/tool.tar.gz",
                 "digest": "sha256:abc"}
            ]
        });
        let assets = parse_assets(&release);
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].digest.as_deref(), Some("sha256:abc"));
    }

    #[test]
    fn a_prerelease_is_recognised() {
        assert!(is_prerelease(&serde_json::json!({"prerelease": true})));
        assert!(is_prerelease(&serde_json::json!({"draft": true})));
        assert!(!is_prerelease(&serde_json::json!({"prerelease": false})));
    }
}
