//! Where state lives on disk, per XDG conventions.

use std::path::PathBuf;

/// Database file name.
pub const DATABASE_FILE: &str = "state.sqlite3";

/// Resolve the default state directory:
/// `$NEXA_STATE_DIR`, else `$XDG_STATE_HOME/nexa`, else `~/.local/state/nexa`.
///
/// # Errors
/// Returns an error string when neither the environment nor the home directory is available,
/// which keeps callers from silently writing to a relative path.
pub fn default_state_dir() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("NEXA_STATE_DIR") {
        return Ok(PathBuf::from(dir));
    }
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME") {
        return Ok(PathBuf::from(dir).join("nexa"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        return Ok(PathBuf::from(home).join(".local/state/nexa"));
    }
    Err("cannot determine a state directory: set NEXA_STATE_DIR or HOME".into())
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
    fn honours_explicit_override() {
        // SAFETY-free environment manipulation is not available in tests; instead assert the
        // path shape of the fallback when nothing is set.
        std::env::remove_var("NEXA_STATE_DIR");
        std::env::remove_var("XDG_STATE_HOME");
        std::env::set_var("HOME", "/home/tester");
        assert_eq!(
            default_state_dir().unwrap(),
            PathBuf::from("/home/tester/.local/state/nexa")
        );
        std::env::set_var("XDG_STATE_HOME", "/xdg");
        assert_eq!(default_state_dir().unwrap(), PathBuf::from("/xdg/nexa"));
        std::env::set_var("NEXA_STATE_DIR", "/custom");
        assert_eq!(default_state_dir().unwrap(), PathBuf::from("/custom"));
    }
}
