//! Everything a command needs, assembled once.
//!
//! Commands receive a [`Context`] and never reach for globals: paths, the state store, the
//! backend and the package source are all explicit. That keeps commands testable and keeps
//! "where does this path come from?" answerable by reading one file.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use nexa_backend::PackageBackend;
use nexa_backend_nix::{NixBackend, NixConfig};
use nexa_profiles::ProfileLayout;
use nexa_repository::LocalRegistry;
use nexa_state::StateStore;

use crate::config::Config;

/// Resolved directories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// State directory.
    pub state_dir: PathBuf,
    /// Cache directory.
    pub cache_dir: PathBuf,
    /// Configuration file.
    pub config_file: PathBuf,
}

impl Paths {
    /// Determine directories from the configuration, then XDG, then `$HOME`.
    ///
    /// # Errors
    /// Fails when no home or state directory can be determined, so Nexa never writes to a
    /// relative path.
    pub fn resolve(config: &Config) -> Result<Self> {
        Self::resolve_with(config, None)
    }

    /// Like [`Paths::resolve`], but remembering which configuration file was actually read.
    ///
    /// Without this, `--config /tmp/x.toml` would report the default path in messages and
    /// follow the default path for repository registration.
    ///
    /// # Errors
    /// Same as [`Paths::resolve`].
    pub fn resolve_with(config: &Config, config_file: Option<&Path>) -> Result<Self> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let state_dir = match &config.paths.state_dir {
            Some(explicit) => PathBuf::from(explicit),
            None => {
                nexa_state::schema::default_state_dir().map_err(|error| anyhow::anyhow!(error))?
            }
        };
        let cache_dir = match &config.paths.cache_dir {
            Some(explicit) => PathBuf::from(explicit),
            None => match std::env::var_os("XDG_CACHE_HOME") {
                Some(cache) => PathBuf::from(cache).join("nexa"),
                None => home
                    .as_ref()
                    .context("cannot determine a cache directory: set HOME or XDG_CACHE_HOME")?
                    .join(".cache/nexa"),
            },
        };
        let config_file = match config_file {
            Some(explicit) => explicit.to_path_buf(),
            None => crate::config::PathsConfig::default_config_file()?,
        };
        Ok(Self {
            state_dir,
            cache_dir,
            config_file,
        })
    }

    /// The profile layout these paths describe.
    #[must_use]
    pub fn layout(&self) -> ProfileLayout {
        let home = std::env::var_os("HOME").map_or_else(|| self.state_dir.clone(), PathBuf::from);
        ProfileLayout::new(home, &self.state_dir)
    }

    /// The state database.
    #[must_use]
    pub fn database(&self) -> PathBuf {
        self.layout().database()
    }
}

/// A fully assembled command environment.
pub struct Context {
    config: Config,
    paths: Paths,
    state: StateStore,
    backend: Box<dyn PackageBackend>,
    registry: Option<LocalRegistry>,
    /// Why `registry` is `None` or what it came from, phrased for the user.
    source_note: Option<String>,
}

impl std::fmt::Debug for Context {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("paths", &self.paths)
            .field("backend", &self.backend.name())
            .field(
                "registry",
                &self.registry.as_ref().map(|r| r.root().to_path_buf()),
            )
            .finish_non_exhaustive()
    }
}

impl Context {
    /// Build a context from configuration.
    ///
    /// # Errors
    /// Fails when paths cannot be determined, the database cannot be opened, the registry is
    /// configured but unreadable, or the backend is not supported.
    pub fn new(config: Config, config_file: &Path) -> Result<Self> {
        let paths = Paths::resolve_with(&config, Some(config_file))?;
        std::fs::create_dir_all(&paths.state_dir)
            .with_context(|| format!("cannot create {}", paths.state_dir.display()))?;
        std::fs::create_dir_all(&paths.cache_dir)
            .with_context(|| format!("cannot create {}", paths.cache_dir.display()))?;
        let state = StateStore::open(paths.database())
            .with_context(|| format!("cannot open {}", paths.database().display()))?;
        let backend: Box<dyn PackageBackend> = Box::new(NixBackend::new(NixConfig {
            binary: config.backend.nix_binary.clone(),
            command_timeout: std::time::Duration::from_secs(config.backend.command_timeout_secs),
            ..NixConfig::default()
        }));
        let (registry, source_note) = resolve_source(&config, &paths, &state)?;
        Ok(Self {
            config,
            paths,
            state,
            backend,
            registry,
            source_note,
        })
    }

    /// Close operations a previous process left `running`.
    ///
    /// A crash or a `SIGKILL` between `begin_operation` and `finish_operation` leaves a row
    /// that no command will ever complete. The backend is authoritative for what is actually
    /// installed, so the honest resolution is to record the interruption rather than to guess
    /// an outcome: the next `nexa verify` compares the profile with the store.
    ///
    /// # Errors
    /// State store failures.
    pub fn recover_interrupted(&self) -> Result<Vec<i64>> {
        let unfinished = self.state.unfinished_operations()?;
        for id in &unfinished {
            self.state.mark_recovered(
                *id,
                "Nexa was interrupted before this operation finished; the profile may or may \
                 not include its changes. Run `nexa verify` to compare it with the store.",
            )?;
        }
        Ok(unfinished)
    }

    /// Configuration in use.
    #[must_use]
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Directories in use.
    #[must_use]
    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// Whether resolution may move to a different channel, and which channels are trusted.
    #[must_use]
    pub fn allow_channel_fallback(&self) -> bool {
        self.config.allow_channel_fallback
    }

    /// How many profile generations to keep.
    #[must_use]
    pub fn keep_generations(&self) -> u32 {
        self.config.keep_generations
    }

    /// The state store.
    #[must_use]
    pub fn state(&self) -> &StateStore {
        &self.state
    }

    /// The backend.
    #[must_use]
    pub fn backend(&self) -> &dyn PackageBackend {
        self.backend.as_ref()
    }

    /// The local registry, or an error explaining how to get one.
    ///
    /// # Errors
    /// When there is neither a configured `paths.registry` nor a verified local copy left by
    /// `nexa sync`.
    pub fn registry(&self) -> Result<&LocalRegistry> {
        self.registry
            .as_ref()
            .ok_or_else(|| match &self.source_note {
                Some(note) => anyhow::anyhow!("{note}"),
                None => anyhow::anyhow!(
                    "no package source configured; set `paths.registry` in {} or run `nexa sync`",
                    self.paths.config_file.display()
                ),
            })
    }

    /// The registry, if one is configured.
    #[must_use]
    pub fn registry_opt(&self) -> Option<&LocalRegistry> {
        self.registry.as_ref()
    }

    /// The user profile named by the configuration (or the `--profile` override).
    ///
    /// # Errors
    /// When the profile name is invalid.
    pub fn user_profile(&self, name: &str) -> Result<nexa_backend::ProfileRef> {
        let path = self.paths.layout().user_profile(name)?;
        Ok(nexa_backend::ProfileRef::new(
            path,
            nexa_backend::model::Scope::User,
        ))
    }

    /// The canonical system name of this machine (`x86_64-linux`).
    #[must_use]
    pub fn system(&self) -> String {
        format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS)
    }

    /// The registry root, if any, for error messages.
    #[must_use]
    pub fn registry_root(&self) -> Option<&Path> {
        self.registry.as_ref().map(LocalRegistry::root)
    }
}

/// Decide what `search`, `info` and `install` read.
///
/// The configured `paths.registry` wins, because it is explicit and it is how a development tree
/// is pointed at a local directory. Otherwise the verified copy a previous `nexa sync` wrote is
/// used. Nothing here touches the network: a command that needs fresh metadata says so and tells
/// the user to sync.
fn resolve_source(
    config: &Config,
    paths: &Paths,
    state: &StateStore,
) -> Result<(Option<LocalRegistry>, Option<String>)> {
    if let Some(root) = &config.paths.registry {
        let registry =
            LocalRegistry::open(root).with_context(|| format!("cannot read registry at {root}"))?;
        return Ok((Some(registry), None));
    }
    let store = nexa_sync::Store::new(paths.cache_dir.clone());
    let now = chrono::Utc::now();
    let mut usable: Vec<(nexa_state::RepositoryRecord, nexa_sync::VerifiedCopy)> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    for record in state.repositories()? {
        if !record.enabled {
            continue;
        }
        match store.current(&record.id) {
            Ok(Some(copy)) if copy.is_expired(now) => problems.push(format!(
                "`{}` metadata expired at {}; run `nexa sync {}`",
                record.id,
                copy.record().expires.to_rfc3339(),
                record.id
            )),
            Ok(Some(copy)) => usable.push((record, copy)),
            Ok(None) => problems.push(format!(
                "`{}` has never been synced; run `nexa sync {}`",
                record.id, record.id
            )),
            Err(error) => problems.push(format!("`{}`: {error}", record.id)),
        }
    }
    match usable.len() {
        0 if problems.is_empty() => Ok((
            None,
            Some(format!(
                "no package source configured; set `paths.registry` in {} or register and sync a \
                 repository",
                paths.config_file.display()
            )),
        )),
        0 => Ok((
            None,
            Some(format!(
                "no verified repository metadata is available: {}",
                problems.join("; ")
            )),
        )),
        1 => {
            let (record, copy) = usable.remove(0);
            let registry = LocalRegistry::open(copy.directory())
                .with_context(|| format!("the local copy of `{}` is damaged", record.id))?;
            Ok((Some(registry), None))
        }
        _ => {
            let ids: Vec<String> = usable.iter().map(|(record, _)| record.id.clone()).collect();
            Ok((
                None,
                Some(format!(
                    "{} repositories have verified metadata ({}); resolving across several \
                     repositories is not implemented yet, so set `paths.registry` to the one you \
                     want to use",
                    ids.len(),
                    ids.join(", ")
                )),
            ))
        }
    }
}

/// Validate that a profile name is a user profile name, not a path.
///
/// # Errors
/// When the name is empty, too long, or contains anything but `a-z`, `0-9` and `-`.
pub fn validate_profile_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("profile name must not be empty");
    }
    if name.len() > 32 {
        bail!("profile name must be at most 32 characters");
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        bail!("profile name may contain only lowercase letters, digits and '-'");
    }
    if name.starts_with('-') || name.ends_with('-') {
        bail!("profile name must start and end with a letter or digit");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn accepts_ordinary_profile_names() {
        for name in ["default", "work", "a1", "my-profile"] {
            assert!(validate_profile_name(name).is_ok(), "{name}");
        }
    }

    #[test]
    fn rejects_paths_and_odd_names() {
        for name in ["", "Work", "a/b", "..", "-x", "x-", "a_b"] {
            assert!(
                validate_profile_name(name).is_err(),
                "{name} should be rejected"
            );
        }
    }

    #[test]
    fn paths_prefer_explicit_configuration() {
        let config = Config::parse(
            "[paths]\nstate_dir = \"/tmp/nexa-test-state\"\ncache_dir = \"/tmp/nexa-test-cache\"",
        )
        .unwrap();
        let paths = Paths::resolve(&config).unwrap();
        assert_eq!(paths.state_dir, PathBuf::from("/tmp/nexa-test-state"));
        assert_eq!(paths.cache_dir, PathBuf::from("/tmp/nexa-test-cache"));
        assert!(paths.database().ends_with("state.sqlite3"));
    }
}
