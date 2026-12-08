//! Where state lives on disk, per XDG conventions.

use std::path::PathBuf;

/// Database file name.
pub const DATABASE_FILE: &str = "state.sqlite3";

/// Resolve the state directory from an environment snapshot.
///
/// Precedence: `NEXA_STATE_DIR`, then `XDG_STATE_HOME/nexa`, then `HOME/.local/state/nexa`.
/// Taking the values as arguments keeps the logic testable without mutating the process
/// environment (which is `unsafe` in Rust 2024 because it races with other threads).
#[must_use]
pub fn resolve_state_dir(
    nexa_state_dir: Option<&str>,
    xdg_state_home: Option<&str>,
    home: Option<&str>,
) -> Option<PathBuf> {
    if let Some(dir) = nexa_state_dir {
        return Some(PathBuf::from(dir));
    }
    if let Some(dir) = xdg_state_home {
        return Some(PathBuf::from(dir).join("nexa"));
    }
    home.map(|home| PathBuf::from(home).join(".local/state/nexa"))
}

/// Default state directory, read from the process environment.
///
/// # Errors
/// Returns an error when no directory can be determined, so callers never write to a
/// relative path by accident.
pub fn default_state_dir() -> Result<PathBuf, String> {
    let var = |name: &str| std::env::var(name).ok();
    resolve_state_dir(
        var("NEXA_STATE_DIR").as_deref(),
        var("XDG_STATE_HOME").as_deref(),
        var("HOME").as_deref(),
    )
    .ok_or_else(|| {
        "cannot determine a state directory: set NEXA_STATE_DIR, XDG_STATE_HOME or HOME".to_string()
    })
}

/// Default database path.
///
/// # Errors
/// As [`default_state_dir`].
pub fn default_database_path() -> Result<PathBuf, String> {
    default_state_dir().map(|dir| dir.join(DATABASE_FILE))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn resolves_expected_precedence() {
        assert_eq!(
            resolve_state_dir(Some("/custom"), Some("/xdg"), Some("/home/t")),
            Some(PathBuf::from("/custom"))
        );
        assert_eq!(
            resolve_state_dir(None, Some("/xdg"), Some("/home/t")),
            Some(PathBuf::from("/xdg/nexa"))
        );
        assert_eq!(
            resolve_state_dir(None, None, Some("/home/t")),
            Some(PathBuf::from("/home/t/.local/state/nexa"))
        );
        assert_eq!(resolve_state_dir(None, None, None), None);
    }

    #[test]
    fn default_database_path_ends_with_the_database_file() {
        if let Ok(path) = default_database_path() {
            assert!(path.ends_with(DATABASE_FILE));
        }
    }
}
