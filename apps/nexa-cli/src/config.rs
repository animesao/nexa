//! On-disk configuration (`config.toml`).
//!
//! Configuration is deliberately small and explicit. Every value has a safe default, so a
//! missing or empty file is valid, and an unknown key is an error rather than a silent no-op.

use std::path::Path;

use anyhow::{Context as _, Result, bail};
use nexa_manifest::Channel;
use serde::{Deserialize, Serialize};

/// Top-level configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Default channel for resolution.
    #[serde(default = "default_channel")]
    pub channel: Channel,
    /// Named profile to operate on unless overridden.
    #[serde(default = "default_profile")]
    pub profile: String,
    /// Directories the CLI uses.
    #[serde(default)]
    pub paths: PathsConfig,
    /// Whether resolution may fall back to other channels.
    #[serde(default)]
    pub allow_channel_fallback: bool,
    /// Generation retention handed to the backend.
    #[serde(default = "default_keep")]
    pub keep_generations: u32,
    impl PathsConfig {
    /// The default configuration file, following XDG.
    ///
    /// # Errors
    /// When neither `XDG_CONFIG_HOME` nor `HOME` is set.
    pub fn default_config_file() -> Result<std::path::PathBuf> {
        if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
            return Ok(std::path::PathBuf::from(dir).join("nexa/config.toml"));
        }
        let home = std::env::var_os("HOME")
            .ok_or_else(|| anyhow::anyhow!("cannot determine a configuration directory: set HOME or XDG_CONFIG_HOME"))?;
        Ok(std::path::PathBuf::from(home).join(".config/nexa/config.toml"))
    }
}

/// Backend selection.
    #[serde(default)]
    pub backend: BackendConfig,
    /// Trust policy overrides.
    #[serde(default)]
    pub policy: PolicyConfig,
}

/// Paths. `None` means "derive from XDG, see [`PathsConfig::resolve`]".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathsConfig {
    /// State directory (database, profiles).
    pub state_dir: Option<String>,
    /// Cache directory (repository metadata).
    pub cache_dir: Option<String>,
    /// Local registry used as the package source.
    pub registry: Option<String>,
}

impl PathsConfig {
    /// The default configuration file, following XDG.
    ///
    /// # Errors
    /// When neither `XDG_CONFIG_HOME` nor `HOME` is set.
    pub fn default_config_file() -> Result<std::path::PathBuf> {
        if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
            return Ok(std::path::PathBuf::from(dir).join("nexa/config.toml"));
        }
        let home = std::env::var_os("HOME")
            .ok_or_else(|| anyhow::anyhow!("cannot determine a configuration directory: set HOME or XDG_CONFIG_HOME"))?;
        Ok(std::path::PathBuf::from(home).join(".config/nexa/config.toml"))
    }
}

/// Backend selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackendConfig {
    // The three `fn` defaults below exist for serde's `#[serde(default = "…")]`, which cannot
    // refer to `Default::default`; the struct's own `Default` is spelled out for clarity.
    /// Backend name. Only `nix` is implemented.
    #[serde(default = "default_backend")]
    pub name: String,
    /// Path or name of the backend executable.
    #[serde(default = "default_nix_binary")]
    pub nix_binary: String,
    /// Seconds the backend may spend on one command.
    #[serde(default = "default_timeout")]
    pub command_timeout_secs: u64,
}

/// Trust policy overrides, all defaulting to the conservative choice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyConfig {
    /// Allow packages marked unfree or restricted.
    #[serde(default)]
    pub allow_unfree: bool,
    /// Allow community repositories.
    #[serde(default)]
    pub allow_community: bool,
    /// Additional channels to trust beyond `stable`.
    #[serde(default)]
    pub allow_channels: Vec<Channel>,
}

fn default_channel() -> Channel {
    Channel::Stable
}

fn default_profile() -> String {
    "default".to_string()
}

fn default_keep() -> u32 {
    10
}

fn default_backend() -> String {
    "nix".to_string()
}

fn default_nix_binary() -> String {
    "nix".to_string()
}

fn default_timeout() -> u64 {
    60 * 60
}

impl Default for Config {
    fn default() -> Self {
        Self {
            channel: default_channel(),
            profile: default_profile(),
            paths: PathsConfig::default(),
            allow_channel_fallback: false,
            keep_generations: default_keep(),
            backend: BackendConfig::default(),
            policy: PolicyConfig::default(),
        }
    }
}

impl Config {
    /// Parse configuration from TOML text.
    ///
    /// # Errors
    /// Syntax errors, unknown keys and unsupported backend names.
    pub fn parse(text: &str) -> Result<Self> {
        let config: Self = toml::from_str(text).context("invalid configuration file")?;
        config.check()?;
        Ok(config)
    }

    /// Load configuration, returning defaults when the file does not exist.
    ///
    /// A missing file is not an error: `nexa` must work immediately after installation. A file
    /// that exists but cannot be read *is* an error, because silently ignoring a user's
    /// configuration is worse than refusing to start.
    ///
    /// # Errors
    /// I/O and parse errors.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let config = Self::parse(&text)
                    .with_context(|| format!("while reading {}", path.display()))?;
                Ok(config)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    /// Load the configuration the user named, or discover the default one.
    ///
    /// A file named with `--config` must exist: silently falling back to defaults would hide a
    /// typo and then behave unlike the file the user believes is in effect.
    ///
    /// # Errors
    /// A missing explicit file, an unreadable file, invalid TOML, or invalid settings.
    pub fn discover(explicit: Option<&Path>) -> Result<Self> {
        match explicit {
            Some(path) => {
                if !path.exists() {
                    bail!("configuration file {} does not exist", path.display());
                }
                Self::load(path)
            }
            None => Self::load(&PathsConfig::default_config_file()?),
        }
    }

    fn check(&self) -> Result<()> {
        if self.backend.name != "nix" {
            bail!(
                "backend `{}` is not implemented; this release supports only `nix`",
                self.backend.name
            );
        }
        if self.backend.command_timeout_secs == 0 {
            bail!("`backend.command_timeout_secs` must be greater than zero");
        }
        if self.keep_generations == 0 {
            bail!("`keep_generations` must be greater than zero");
        }
        Ok(())
    }

    /// The trust policy this configuration implies.
    #[must_use]
    pub fn trust_policy(&self) -> nexa_security::policy::TrustPolicy {
        let mut allowed = std::collections::BTreeSet::new();
        allowed.insert(self.channel.to_string());
        for channel in &self.policy.allow_channels {
            allowed.insert(channel.to_string());
        }
        nexa_security::policy::TrustPolicy {
            allowed_channels: allowed,
            allow_community: self.policy.allow_community,
            allow_unfree: self.policy.allow_unfree,
            ..nexa_security::policy::TrustPolicy::default()
        }
    }
}

impl Default for BackendConfig {
    fn default() -> Self {
        Self {
            name: default_backend(),
            nix_binary: default_nix_binary(),
            command_timeout_secs: default_timeout(),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn an_empty_file_is_valid() {
        let config = Config::parse("").unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(config.channel, Channel::Stable);
        assert_eq!(config.profile, "default");
        assert!(!config.allow_channel_fallback);
    }

    #[test]
    fn reads_documented_keys() {
        let config = Config::parse(
            r#"
channel = "testing"
profile = "work"
allow_channel_fallback = true
keep_generations = 3

[paths]
state_dir = "/tmp/nexa-state"
registry = "/srv/registry"

[backend]
nix_binary = "/run/current-system/sw/bin/nix"
command_timeout_secs = 120

[policy]
allow_unfree = true
allow_channels = ["testing", "edge"]
"#,
        )
        .unwrap();
        assert_eq!(config.channel, Channel::Testing);
        assert_eq!(config.profile, "work");
        assert_eq!(config.keep_generations, 3);
        assert_eq!(config.paths.registry.as_deref(), Some("/srv/registry"));
        assert_eq!(config.backend.command_timeout_secs, 120);
        let policy = config.trust_policy();
        assert!(policy.allowed_channels.contains("edge"));
        assert!(policy.allow_unfree);
    }

    #[test]
    fn rejects_unknown_keys_and_other_backends() {
        assert!(Config::parse("colour = \"blue\"").is_err());
        assert!(Config::parse("[backend]\nname = \"apt\"").is_err());
        assert!(Config::parse("keep_generations = 0").is_err());
        assert!(Config::parse("[backend]\ncommand_timeout_secs = 0").is_err());
    }

    #[test]
    fn a_missing_file_yields_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::load(&dir.path().join("config.toml")).unwrap();
        assert_eq!(config, Config::default());
    }

    #[test]
    fn an_unreadable_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::create_dir(&path).unwrap();
        assert!(Config::load(&path).is_err());
    }
}
