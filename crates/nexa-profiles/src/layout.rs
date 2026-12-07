//! Where profiles, configuration and caches live.
//!
//! All paths are explicit values, never inferred from the current working directory, and
//! user/system locations come from different functions. A profile name is validated so it
//! can never contain a path separator or `..`.

use std::path::{Path, PathBuf};

use crate::error::ProfileError;

/// Default managed system profile, created by the NixOS module.
pub const SYSTEM_PROFILE: &str = "/nix/var/nix/profiles/nexa/system";

/// Longest allowed profile name.
const MAX_NAME: usize = 32;

/// Paths Nexa writes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileLayout {
    home: PathBuf,
    state_dir: PathBuf,
    cache_dir: PathBuf,
    config_file: PathBuf,
}

impl ProfileLayout {
    /// Build a layout from a home directory and a state directory.
    #[must_use]
    pub fn new(home: impl Into<PathBuf>, state_dir: impl Into<PathBuf>) -> Self {
        let home = home.into();
        let state_dir = state_dir.into();
        let cache_dir = std::env::var_os("XDG_CACHE_HOME")
            .map_or_else(|| home.join(".cache"), PathBuf::from)
            .join("nexa");
        let config_file = std::env::var_os("XDG_CONFIG_HOME")
            .map_or_else(|| home.join(".config"), PathBuf::from)
            .join("nexa/config.toml");
        Self {
            home,
            state_dir,
            cache_dir,
            config_file,
        }
    }

    /// Home directory.
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// State directory (database, profiles).
    #[must_use]
    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    /// Cache directory.
    #[must_use]
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Configuration file.
    #[must_use]
    pub fn config_file(&self) -> &Path {
        &self.config_file
    }

    /// Directory holding user profile symlinks.
    #[must_use]
    pub fn user_profile_dir(&self) -> PathBuf {
        self.state_dir.join("profiles")
    }

    /// The database file.
    #[must_use]
    pub fn database(&self) -> PathBuf {
        self.state_dir.join(nexa_state::schema::DATABASE_FILE)
    }

    /// Path of a named user profile.
    ///
    /// # Errors
    /// [`ProfileError::InvalidName`] when the name is empty, too long, or contains anything
    /// other than lowercase letters, digits and `-`.
    pub fn user_profile(&self, name: &str) -> Result<PathBuf, ProfileError> {
        validate_name(name)?;
        Ok(self.user_profile_dir().join(name))
    }

    /// The default user profile.
    ///
    /// # Errors
    /// Cannot fail for the literal default name; the signature keeps call sites uniform.
    pub fn default_user_profile(&self) -> Result<PathBuf, ProfileError> {
        self.user_profile("default")
    }

    /// The managed system profile path (never created by user-scope operations).
    #[must_use]
    pub fn system_profile() -> PathBuf {
        PathBuf::from(SYSTEM_PROFILE)
    }
}

fn validate_name(name: &str) -> Result<(), ProfileError> {
    let invalid = |reason: &str| {
        Err(ProfileError::InvalidName {
            name: name.to_string(),
            reason: reason.to_string(),
        })
    };
    if name.is_empty() {
        return invalid("name is empty");
    }
    if name.len() > MAX_NAME {
        return invalid("name is longer than 32 characters");
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return invalid("use only lowercase letters, digits and '-'");
    }
    if name.starts_with('-') || name.ends_with('-') {
        return invalid("name must not start or end with '-'");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    fn layout() -> ProfileLayout {
        ProfileLayout::new("/home/tester", "/home/tester/.local/state/nexa")
    }

    #[test]
    fn computes_paths() {
        let layout = layout();
        assert_eq!(
            layout.user_profile("default").unwrap(),
            PathBuf::from("/home/tester/.local/state/nexa/profiles/default")
        );
        assert_eq!(
            layout.database(),
            PathBuf::from("/home/tester/.local/state/nexa/state.sqlite3")
        );
        assert!(layout.config_file().ends_with("nexa/config.toml"));
        assert_eq!(
            ProfileLayout::system_profile(),
            PathBuf::from(SYSTEM_PROFILE)
        );
    }

    #[test]
    fn rejects_unsafe_profile_names() {
        let layout = layout();
        for bad in [
            "",
            "../system",
            "a/b",
            "Upper",
            "with space",
            "-leading",
            "x".repeat(33).as_str(),
        ] {
            assert!(
                layout.user_profile(bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn user_and_system_profiles_are_distinct() {
        let layout = layout();
        assert!(
            !layout
                .user_profile("system")
                .unwrap()
                .starts_with("/nix/var")
        );
        assert!(ProfileLayout::system_profile().starts_with("/nix/var/nix/profiles"));
    }
}
