//! The declarative description of what a system should contain.
//!
//! This mirrors `nexa.system` in the NixOS module (`nix/modules/nexa.nix`): the module writes it,
//! `nexa system plan` reads it. Keeping one format for both directions means the plan a user
//! reviews is generated from the same data Nix evaluates, not from a second, drifting copy.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use nexa_manifest::Channel;

use crate::error::SystemError;

/// A system-wide Nexa declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    /// Format version. A newer format is refused rather than partially understood.
    #[serde(default = "default_format")]
    pub format: u32,
    /// Whether Nexa manages system packages on this machine.
    #[serde(default)]
    pub enable: bool,
    /// Channel system packages come from.
    #[serde(default = "default_channel")]
    pub channel: Channel,
    /// Repositories the system trusts, as `<id> = <base url>`.
    #[serde(default)]
    pub repositories: BTreeMap<String, String>,
    /// Repositories enabled on this machine (`services.nexa.repositories` selects by name).
    #[serde(default)]
    pub enabled_repositories: Vec<String>,
    /// Packages installed system-wide, by id.
    #[serde(default)]
    pub system_packages: Vec<String>,
    /// Additional binary cache to trust, if any.
    #[serde(default)]
    pub cache: Option<String>,
    /// Whether to substitute from the binary cache (never disables signature checking).
    #[serde(default = "default_true")]
    pub use_cache: bool,
    /// Whether `nexa system rebuild` may run at all on this machine.
    #[serde(default)]
    pub allow_rebuild: bool,
    /// Systems this declaration is intended for, for a cross-check against the running one.
    #[serde(default)]
    pub systems: Vec<String>,
}

/// Declaration format understood by this build.
pub const DECLARATION_FORMAT: u32 = 1;

fn default_format() -> u32 {
    DECLARATION_FORMAT
}

fn default_channel() -> Channel {
    Channel::Stable
}

const fn default_true() -> bool {
    true
}

impl Declaration {
    /// Parse a declaration.
    ///
    /// # Errors
    /// [`SystemError::Declaration`] for syntax errors, unknown keys and newer formats.
    pub fn parse(text: &str, path: &Path) -> Result<Self, SystemError> {
        let declaration: Self = toml::from_str(text).map_err(|e| SystemError::Declaration {
            path: path.to_path_buf(),
            detail: e.to_string(),
        })?;
        if declaration.format > DECLARATION_FORMAT {
            return Err(SystemError::Declaration {
                path: path.to_path_buf(),
                detail: format!(
                    "format {} is newer than this Nexa understands ({}); upgrade Nexa rather than \
                     guessing what the extra fields mean",
                    declaration.format, DECLARATION_FORMAT
                ),
            });
        }
        declaration.check(path)?;
        Ok(declaration)
    }

    /// Read a declaration file.
    ///
    /// # Errors
    /// [`SystemError::Io`] when unreadable, plus [`Declaration::parse`] errors.
    pub fn load(path: &Path) -> Result<Self, SystemError> {
        let text = std::fs::read_to_string(path).map_err(|source| SystemError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::parse(&text, path)
    }

    fn check(&self, path: &Path) -> Result<(), SystemError> {
        let refuse = |detail: String| SystemError::Declaration {
            path: path.to_path_buf(),
            detail,
        };
        for id in &self.system_packages {
            if nexa_manifest::PackageId::new(id.clone()).is_err() {
                return Err(refuse(format!("`{id}` is not a valid package id")));
            }
        }
        // Duplicates are a mistake worth naming: the user believes two entries say two things.
        let mut seen = std::collections::BTreeSet::new();
        for id in &self.system_packages {
            if !seen.insert(id) {
                return Err(refuse(format!("package `{id}` is listed twice")));
            }
        }
        for (id, url) in &self.repositories {
            if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || id.is_empty() {
                return Err(refuse(format!(
                    "repository id `{id}` must be non-empty and use only a-z, 0-9 and '-'"
                )));
            }
            if !url.starts_with("https://") && !url.starts_with("file://") {
                return Err(refuse(format!(
                    "repository `{id}` uses `{url}`; only https and file URLs are fetched"
                )));
            }
        }
        for id in &self.enabled_repositories {
            if !self.repositories.contains_key(id) {
                return Err(refuse(format!(
                    "`{id}` is enabled but not declared in `repositories`"
                )));
            }
        }
        if let Some(cache) = &self.cache
            && !cache.starts_with("https://")
        {
            return Err(refuse(format!(
                "binary cache `{cache}` must be an https URL; a cache adds signatures to verify, \
                 it does not replace the repository's"
            )));
        }
        Ok(())
    }

    /// Whether this declaration targets `system`.
    #[must_use]
    pub fn targets(&self, system: &str) -> bool {
        self.systems.is_empty() || self.systems.iter().any(|declared| declared == system)
    }

    /// The repositories to sync, in a stable order.
    #[must_use]
    pub fn repositories_to_sync(&self) -> Vec<(String, String)> {
        self.enabled_repositories
            .iter()
            .filter_map(|id| {
                self.repositories
                    .get(id)
                    .map(|url| (id.clone(), url.clone()))
            })
            .collect()
    }
}

/// Where the module writes the declaration it evaluated.
pub const DECLARATION_PATH: &str = "/etc/nexa/system.toml";

/// The declaration file a plan reads.
#[must_use]
pub fn default_path() -> PathBuf {
    PathBuf::from(DECLARATION_PATH)
}

impl Default for Declaration {
    fn default() -> Self {
        Self {
            format: DECLARATION_FORMAT,
            enable: false,
            channel: Channel::Stable,
            repositories: BTreeMap::new(),
            enabled_repositories: Vec::new(),
            system_packages: Vec::new(),
            cache: None,
            use_cache: true,
            allow_rebuild: false,
            systems: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    fn parse(text: &str) -> Result<Declaration, SystemError> {
        Declaration::parse(text, Path::new("system.toml"))
    }

    #[test]
    fn a_minimal_declaration_is_valid() {
        let declaration =
            parse("enable = true\nsystem_packages = [\"hello\", \"firefox\"]").unwrap();
        assert!(declaration.enable);
        assert_eq!(declaration.channel, Channel::Stable);
        assert!(
            declaration.use_cache,
            "substitution is on unless turned off"
        );
        assert!(!declaration.allow_rebuild, "rebuild needs explicit consent");
        assert_eq!(declaration.format, DECLARATION_FORMAT);
    }

    #[test]
    fn unknown_keys_and_newer_formats_are_refused() {
        assert!(parse("enable = true\ncolour = \"blue\"").is_err());
        let error = parse("format = 9").unwrap_err();
        assert!(
            error.to_string().contains("newer than this Nexa"),
            "{error}"
        );
    }

    #[test]
    fn duplicate_packages_are_named() {
        let error = parse("system_packages = [\"hello\", \"hello\"]").unwrap_err();
        assert!(error.to_string().contains("listed twice"), "{error}");
    }

    #[test]
    fn an_invalid_package_id_is_refused() {
        assert!(parse("system_packages = [\"../etc/passwd\"]").is_err());
    }

    #[test]
    fn repositories_must_be_fetchable() {
        let error = parse("[repositories]\nofficial = \"http://example.org/\"").unwrap_err();
        assert!(error.to_string().contains("https"), "{error}");
        assert!(parse("[repositories]\nofficial = \"https://example.org/\"").is_ok());
    }

    #[test]
    fn enabling_an_undeclared_repository_is_refused() {
        let error = parse("enabled_repositories = [\"official\"]").unwrap_err();
        assert!(error.to_string().contains("not declared"), "{error}");
    }

    #[test]
    fn a_plaintext_cache_is_refused() {
        let error = parse("cache = \"http://cache.example.org/\"").unwrap_err();
        assert!(error.to_string().contains("https URL"), "{error}");
    }

    #[test]
    fn systems_restrict_the_declaration() {
        let declaration = parse("systems = [\"x86_64-linux\"]").unwrap();
        assert!(declaration.targets("x86_64-linux"));
        assert!(!declaration.targets("aarch64-linux"));
        // No `systems` means "wherever it applies", which is the schema's default.
        assert!(parse("enable = true").unwrap().targets("riscv64-linux"));
    }

    #[test]
    fn only_enabled_repositories_are_synced() {
        let declaration = parse(
            r#"[repositories]
official = "https://packages.example.org/nexa/"
local = "file:///srv/nexa"

enabled_repositories = ["official"]
"#,
        )
        .unwrap();
        assert_eq!(
            declaration.repositories_to_sync(),
            vec![(
                "official".to_string(),
                "https://packages.example.org/nexa/".to_string()
            )]
        );
    }
}
