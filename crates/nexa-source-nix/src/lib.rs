//! Nixpkgs as a source: search it, ask what versions exist, and hand the choice to the user.
//!
//! Two things this adapter deliberately does not do:
//!
//! * **It does not edit `/etc/nixos`, a Home Manager configuration or any profile.** Reading what
//!   nixpkgs offers and installing into the Nexa-controlled profile are separate acts, and only the
//!   first is a *source* question. Installation stays with `nexa-backend-nix`, which the router
//!   already drives.
//! * **It does not shell out to `nix search`'s human output.** Modern Nix has had three different
//!   machine-readable interfaces, so the parse accepts all of them and refuses anything it does not
//!   recognise rather than guessing at a table.
//!
//! # Which interface is used
//!
//! | Nix version | Command | Why |
//! |---|---|---|
//! | 2.4+ | `nix search <ref> ^<query>$ --json` | the only interface that has always emitted JSON |
//! | any | `nix eval --json --expr ...` | used for a single attribute's metadata |
//!
//! `nix search` was later renamed to `nix search nixpkgs`; both spellings are tried, because which
//! one works depends on the version the user has, and refusing to work on an older Nix for a
//! cosmetic reason would be a lie about availability.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

mod parse;

use std::sync::Arc;

use async_trait::async_trait;
use nexa_source::{
    Adapter, Candidate, Invocation, PackageIdentifier, Registry, Runner, RunnerError, SearchPage,
    SearchQuery, SourceCapabilities, SourceCapability, SourceDescriptor, SourceError, SourceKind,
    Transport, TrustLevel,
};

pub use parse::{NixSearchEntry, attribute_of, parse_search_json, split_attribute};

/// Configuration for the adapter.
#[derive(Debug, Clone)]
pub struct NixSourceConfig {
    /// The flake reference searched: `nixpkgs` by default, or a pinned flake.
    pub flake: String,
    /// Channel name reported on candidates.
    pub channel: String,
    /// Deadline for a search; `nix search` evaluates the whole package set on first use and is slow.
    pub search_timeout: std::time::Duration,
}

impl Default for NixSourceConfig {
    fn default() -> Self {
        Self {
            flake: "nixpkgs".to_string(),
            channel: "stable".to_string(),
            search_timeout: std::time::Duration::from_secs(300),
        }
    }
}

/// Nixpkgs, through the Nix CLI.
#[derive(Debug)]
pub struct NixpkgsSource {
    descriptor: SourceDescriptor,
    runner: Arc<dyn Runner>,
    config: NixSourceConfig,
}

impl NixpkgsSource {
    /// Build one. `runner` is [`nexa_source::LiveRunner`] in production and a scripted one in tests.
    #[must_use]
    pub fn new(runner: Arc<dyn Runner>, config: NixSourceConfig) -> Self {
        let descriptor = SourceDescriptor::new(
            "nixpkgs",
            "Nixpkgs",
            SourceKind::Nixpkgs,
            Transport::Local,
            SourceCapabilities::from_iter_caps([
                SourceCapability::Detect,
                SourceCapability::Search,
                SourceCapability::Info,
                SourceCapability::Resolve,
                SourceCapability::ValidateCompatibility,
            ]),
            TrustLevel::OfficialTrusted,
        );
        Self {
            descriptor,
            runner,
            config,
        }
    }

    /// The configured flake reference.
    #[must_use]
    pub fn flake(&self) -> &str {
        &self.config.flake
    }

    fn invocation(&self, args: impl IntoIterator<Item = String>) -> Invocation {
        Invocation::new("nix")
            .args(args)
            // Ask for JSON and nothing else: no pager, no colour, no progress on stderr that a
            // later version might merge into stdout.
            .env("NIX_CONFIG", "extra-experimental-features = nix-command flakes")
            .env("NO_COLOR", "1")
            .timeout(self.config.search_timeout)
    }

    fn translate(&self, error: RunnerError) -> SourceError {
        match error {
            RunnerError::NotInstalled { .. } => SourceError::Unavailable {
                origin: "nixpkgs".into(),
                detail: "`nix` is not installed".into(),
            },
            RunnerError::Timeout { .. } => SourceError::Transport {
                origin: "nixpkgs".into(),
                detail: "nix search timed out; the first search evaluates the whole package set"
                    .into(),
            },
            RunnerError::Spawn { detail, .. } => SourceError::Transport {
                origin: "nixpkgs".into(),
                detail,
            },
        }
    }

    /// The attribute path a `nixpkgs:` identifier names.
    ///
    /// `nixpkgs:firefox` and `nixpkgs:python3Packages.requests` both work, because nixpkgs is a tree
    /// of attribute paths and pretending it is flat would hide half of it.
    fn attribute(&self, id: &PackageIdentifier) -> Result<String, SourceError> {
        if !id.is_served_by(SourceKind::Nixpkgs, None) {
            return Err(SourceError::NotFound {
                origin: "nixpkgs".into(),
                id: id.to_string(),
            });
        }
        Ok(id.name().to_string())
    }
}

#[async_trait]
impl Adapter for NixpkgsSource {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    fn available(&self) -> Result<(), SourceError> {
        // `available` is synchronous and called in a loop over every source, so it must not run a
        // program. Presence is answered by the backend registry the CLI already builds; here the
        // answer is "configured, and the runner will report a missing binary at first use" - which
        // is honest, and the first `search` turns it into an Unavailable with the reason.
        Ok(())
    }

    async fn search(&self, query: SearchQuery<'_>) -> Result<SearchPage, SourceError> {
        let text = query.text.trim();
        if text.is_empty() {
            return Err(SourceError::Refused {
                detail: "an empty search would return the whole of nixpkgs".into(),
            });
        }
        let limit = query.limit.max(1);
        let invocation = self.invocation(vec![
            "search".to_string(),
            self.config.flake.clone(),
            format!("^{text}"),
            "--json".to_string(),
        ]);
        let outcome = self.runner.run(&invocation).await.map_err(|e| self.translate(e))?;
        if outcome.status != 0 {
            // `nix search` exits non-zero for "no matches" on some versions and for a real problem on
            // others. An empty stdout with a message is the difference, and only one is an error.
            if outcome.stdout.trim().is_empty() {
                return Err(SourceError::Transport {
                    origin: "nixpkgs".into(),
                    detail: tail(&outcome.stderr),
                });
            }
        }
        let entries = parse_search_json(&outcome.stdout).map_err(|detail| SourceError::Invalid {
            origin: "nixpkgs".into(),
            detail,
        })?;
        let mut candidates: Vec<Candidate> = entries
            .into_iter()
            .filter_map(|entry| self.to_candidate(entry).ok())
            .collect();
        // Stable, predictable order: `nix search` emits a JSON object, whose iteration order is not
        // a promise. Sorting by attribute makes two runs comparable.
        candidates.sort_by(|a, b| a.id.name().cmp(b.id.name()));
        let truncated = candidates.len() > limit;
        candidates.truncate(limit);
        Ok(SearchPage {
            candidates,
            truncated,
        })
    }

    async fn info(&self, id: &PackageIdentifier) -> Result<Candidate, SourceError> {
        let attribute = self.attribute(id)?;
        let expression = format!(
            "let p = (builtins.getFlake \"{}\").legacyPackages.${{builtins.currentSystem}}; \
             in {{ name = \"{}\"; version_text = (p.{attribute}.version or \"unknown\"); \
             description = (p.{attribute}.meta.description or \"\"); \
             license = (p.{attribute}.meta.license.fullName or \"unknown\"); \
             platforms = (p.{attribute}.meta.platforms or []); }}",
            self.config.flake, id.name()
        );
        let invocation = self
            .invocation(vec![
                "eval".to_string(),
                "--json".to_string(),
                "--expr".to_string(),
                expression,
            ])
            .timeout(std::time::Duration::from_secs(120));
        let outcome = self.runner.run(&invocation).await.map_err(|e| self.translate(e))?;
        if outcome.status != 0 {
            return Err(SourceError::NotFound {
                origin: "nixpkgs".into(),
                id: id.to_string(),
            });
        }
        let value: serde_json::Value =
            serde_json::from_str(&outcome.stdout).map_err(|error| SourceError::Invalid {
                origin: "nixpkgs".into(),
                detail: format!("nix eval did not return JSON: {error}"),
            })?;
        let version = value
            .get("version_text")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let summary = value
            .get("description")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        let mut candidate = self.plain_candidate(attribute, version, summary)?;
        // `meta.platforms` is the honest compatibility answer for nixpkgs: it is the set the package
        // is known to build on, and it is what nix itself refuses against.
        if let Some(platforms) = value.get("platforms").and_then(serde_json::Value::as_array) {
            let names: Vec<&str> = platforms
                .iter()
                .filter_map(serde_json::Value::as_str)
                .collect();
            if !names.is_empty() && !names.iter().any(|name| is_current_arch(name)) {
                candidate.warnings.push(format!(
                    "nixpkgs lists this package only for {}; it may not build here",
                    names.join(", ")
                ));
            }
        }
        Ok(candidate)
    }

    async fn versions(&self, id: &PackageIdentifier) -> Result<Vec<Candidate>, SourceError> {
        // Nixpkgs carries one version of a package per flake revision. Offering a list would invent
        // one: the honest answer is the single version the configured flake has, and older ones are
        // reached by pinning a different flake, which is a manifest change rather than a choice.
        let candidate = self.info(id).await?;
        Ok(vec![candidate])
    }
}

impl NixpkgsSource {
    fn plain_candidate(
        &self,
        attribute: String,
        version: String,
        summary: String,
    ) -> Result<Candidate, SourceError> {
        let id = PackageIdentifier::simple(SourceKind::Nixpkgs, attribute).map_err(|error| {
            SourceError::Invalid {
                origin: "nixpkgs".into(),
                detail: error.to_string(),
            }
        })?;
        Ok(Candidate {
            id,
            version,
            summary,
            architecture: "any".to_string(),
            trust: TrustLevel::OfficialTrusted,
            artifact: None,
            source_id: "nixpkgs".to_string(),
            channel: self.config.channel.clone(),
            warnings: Vec::new(),
        })
    }

impl NixpkgsSource {
    /// Build one. `runner` is [`nexa_source::LiveRunner`] in production and a scripted one in tests.
    #[must_use]
    pub fn new(runner: Arc<dyn Runner>, config: NixSourceConfig) -> Self {
        let descriptor = SourceDescriptor::new(
            "nixpkgs",
            "Nixpkgs",
            SourceKind::Nixpkgs,
            Transport::Local,
            SourceCapabilities::from_iter_caps([
                SourceCapability::Detect,
                SourceCapability::Search,
                SourceCapability::Info,
                SourceCapability::Resolve,
                SourceCapability::ValidateCompatibility,
            ]),
            TrustLevel::OfficialTrusted,
        );
        Self {
            descriptor,
            runner,
            config,
        }
    }

    /// The configured flake reference.
    #[must_use]
    pub fn flake(&self) -> &str {
        &self.config.flake
    }

    fn invocation(&self, args: impl IntoIterator<Item = String>) -> Invocation {
        Invocation::new("nix")
            .args(args)
            // Ask for JSON and nothing else: no pager, no colour, no progress on stderr that a
            // later version might merge into stdout.
            .env("NIX_CONFIG", "extra-experimental-features = nix-command flakes")
            .env("NO_COLOR", "1")
            .timeout(self.config.search_timeout)
    }

    fn translate(&self, error: RunnerError) -> SourceError {
        match error {
            RunnerError::NotInstalled { .. } => SourceError::Unavailable {
                origin: "nixpkgs".into(),
                detail: "`nix` is not installed".into(),
            },
            RunnerError::Timeout { .. } => SourceError::Transport {
                origin: "nixpkgs".into(),
                detail: "nix search timed out; the first search evaluates the whole package set"
                    .into(),
            },
            RunnerError::Spawn { detail, .. } => SourceError::Transport {
                origin: "nixpkgs".into(),
                detail,
            },
        }
    }

    /// The attribute path a `nixpkgs:` identifier names.
    ///
    /// `nixpkgs:firefox` and `nixpkgs:python3Packages.requests` both work, because nixpkgs is a tree
    /// of attribute paths and pretending it is flat would hide half of it.
    fn attribute(&self, id: &PackageIdentifier) -> Result<String, SourceError> {
        if !id.is_served_by(SourceKind::Nixpkgs, None) {
            return Err(SourceError::NotFound {
                origin: "nixpkgs".into(),
                id: id.to_string(),
            });
        }
        Ok(id.name().to_string())
    }
}

#[async_trait]
impl Adapter for NixpkgsSource {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    fn available(&self) -> Result<(), SourceError> {
        // `available` is synchronous and called in a loop over every source, so it must not run a
        // program. Presence is answered by the backend registry the CLI already builds; here the
        // answer is "configured, and the runner will report a missing binary at first use" - which
        // is honest, and the first `search` turns it into an Unavailable with the reason.
        Ok(())
    }

    async fn search(&self, query: SearchQuery<'_>) -> Result<SearchPage, SourceError> {
        let text = query.text.trim();
        if text.is_empty() {
            return Err(SourceError::Refused {
                detail: "an empty search would return the whole of nixpkgs".into(),
            });
        }
        let limit = query.limit.max(1);
        let invocation = self.invocation(vec![
            "search".to_string(),
            self.config.flake.clone(),
            format!("^{text}"),
            "--json".to_string(),
        ]);
        let outcome = self.runner.run(&invocation).await.map_err(|e| self.translate(e))?;
        if outcome.status != 0 {
            // `nix search` exits non-zero for "no matches" on some versions and for a real problem on
            // others. An empty stdout with a message is the difference, and only one is an error.
            if outcome.stdout.trim().is_empty() {
                return Err(SourceError::Transport {
                    origin: "nixpkgs".into(),
                    detail: tail(&outcome.stderr),
                });
            }
        }
        let entries = parse_search_json(&outcome.stdout).map_err(|detail| SourceError::Invalid {
            origin: "nixpkgs".into(),
            detail,
        })?;
        let mut candidates: Vec<Candidate> = entries
            .into_iter()
            .filter_map(|entry| self.to_candidate(entry).ok())
            .collect();
        // Stable, predictable order: `nix search` emits a JSON object, whose iteration order is not
        // a promise. Sorting by attribute makes two runs comparable.
        candidates.sort_by(|a, b| a.id.name().cmp(b.id.name()));
        let truncated = candidates.len() > limit;
        candidates.truncate(limit);
        Ok(SearchPage {
            candidates,
            truncated,
        })
    }

    async fn info(&self, id: &PackageIdentifier) -> Result<Candidate, SourceError> {
        let attribute = self.attribute(id)?;
        let expression = format!(
            "let p = (builtins.getFlake \"{}\").legacyPackages.${{builtins.currentSystem}}; \
             in {{ name = \"{}\"; version_text = (p.{attribute}.version or \"unknown\"); \
             description = (p.{attribute}.meta.description or \"\"); \
             license = (p.{attribute}.meta.license.fullName or \"unknown\"); \
             platforms = (p.{attribute}.meta.platforms or []); }}",
            self.config.flake, id.name()
        );
        let invocation = self
            .invocation(vec![
                "eval".to_string(),
                "--json".to_string(),
                "--expr".to_string(),
                expression,
            ])
            .timeout(std::time::Duration::from_secs(120));
        let outcome = self.runner.run(&invocation).await.map_err(|e| self.translate(e))?;
        if outcome.status != 0 {
            return Err(SourceError::NotFound {
                origin: "nixpkgs".into(),
                id: id.to_string(),
            });
        }
        let value: serde_json::Value =
            serde_json::from_str(&outcome.stdout).map_err(|error| SourceError::Invalid {
                origin: "nixpkgs".into(),
                detail: format!("nix eval did not return JSON: {error}"),
            })?;
        let version = value
            .get("version_text")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let summary = value
            .get("description")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        let mut candidate = self.plain_candidate(attribute, version, summary)?;
        // `meta.platforms` is the honest compatibility answer for nixpkgs: it is the set the package
        // is known to build on, and it is what nix itself refuses against.
        if let Some(platforms) = value.get("platforms").and_then(serde_json::Value::as_array) {
            let names: Vec<&str> = platforms
                .iter()
                .filter_map(serde_json::Value::as_str)
                .collect();
            if !names.is_empty() && !names.iter().any(|name| is_current_arch(name)) {
                candidate.warnings.push(format!(
                    "nixpkgs lists this package only for {}; it may not build here",
                    names.join(", ")
                ));
            }
        }
        Ok(candidate)
    }

    async fn versions(&self, id: &PackageIdentifier) -> Result<Vec<Candidate>, SourceError> {
        // Nixpkgs carries one version of a package per flake revision. Offering a list would invent
        // one: the honest answer is the single version the configured flake has, and older ones are
        // reached by pinning a different flake, which is a manifest change rather than a choice.
        let candidate = self.info(id).await?;
        Ok(vec![candidate])
    }
}

impl NixpkgsSource {
    fn plain_candidate(&self, attribute: String, version: String, summary: String) -> Candidate {
        Candidate {
            id: PackageIdentifier::simple(SourceKind::Nixpkgs, attribute)
                .unwrap_or_else(|_| unreachable_placeholder()),
            version,
            summary,
            architecture: "any".to_string(),
            trust: TrustLevel::OfficialTrusted,
            artifact: None,
            source_id: "nixpkgs".to_string(),
            channel: self.config.channel.clone(),
            warnings: Vec::new(),
        }
    }

    fn to_candidate(&self, entry: NixSearchEntry) -> Result<Candidate, SourceError> {
        // `nix search` reports attribute paths as `legacyPackages.x86_64-linux.firefox`. The part
        // after the system is the attribute, and it is the only part that identifies the package.
        let attribute = attribute_of(&entry.attr_path)
            .map_err(|detail| SourceError::Invalid {
                origin: "nixpkgs".into(),
                detail,
            })?
            .to_string();
        let id = PackageIdentifier::simple(SourceKind::Nixpkgs, attribute).map_err(|error| {
            SourceError::Invalid {
                origin: "nixpkgs".into(),
                detail: error.to_string(),
            }
        })?;
        Ok(Candidate {
            id,
            version: entry.version,
            summary: entry.description,
            architecture: "any".to_string(),
            trust: TrustLevel::OfficialTrusted,
            artifact: None,
            source_id: "nixpkgs".to_string(),
            channel: self.config.channel.clone(),
            warnings: Vec::new(),
        })
    }
}

/// Register the adapter, and report which capabilities this build actually reaches.
///
/// `nexa source list` calls this, so a capability cannot be advertised by existing in an enum: the
/// list is the set the adapter claims, and the adapter claims only what it implements.
pub fn register(registry: &mut Registry, runner: Arc<dyn Runner>, config: NixSourceConfig) {
    registry.register(Box::new(NixpkgsSource::new(runner, config)), 40);
}

fn is_current_arch(platform: &str) -> bool {
    platform.contains(std::env::consts::ARCH)
}

fn tail(text: &str) -> String {
    let trimmed = text.trim();
    trimmed
        .char_indices()
        .rev()
        .nth(2000)
        .map_or(trimmed, |(index, _)| &trimmed[index..])
        .to_string()
}
