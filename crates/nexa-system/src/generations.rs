//! Real NixOS generations, read from the system profile.
//!
//! Nexa deliberately does not keep its own idea of "the last good system". NixOS already does, in
//! `/nix/var/nix/profiles/system-<n>-link`, and `nixos-rebuild --rollback` knows how to use it.
//! Any second record would be a cache that could disagree with the bootloader, and the one that
//! matters at boot time is NixOS's.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::error::SystemError;

/// Where NixOS keeps system generations. Fixed by NixOS, not a Nexa setting.
pub const SYSTEM_PROFILE_DIR: &str = "/nix/var/nix/profiles";

/// One system generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SystemGeneration {
    /// Generation number, as NixOS numbers it.
    pub number: u64,
    /// Path of the generation link.
    pub path: PathBuf,
    /// When the link was created.
    pub created_at: Option<DateTime<Utc>>,
    /// The kernel package the generation boots, if it can be read.
    pub kernel: Option<String>,
    /// The NixOS release recorded in the generation, if it can be read.
    pub release: Option<String>,
    /// Whether this is the generation the bootloader will start.
    pub active: bool,
}

/// The system generations of this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SystemState {
    /// Generation links, newest first.
    pub generations: Vec<SystemGeneration>,
    /// The generation currently active, if it could be determined.
    pub current: Option<u64>,
    /// Release of the running system, if readable.
    pub running_release: Option<String>,
}

impl SystemState {
    /// Read the generations under a profile directory.
    ///
    /// `root` exists so the function is testable against a copy of the real layout; production
    /// callers pass [`SYSTEM_PROFILE_DIR`].
    ///
    /// # Errors
    /// [`SystemError::NotNixOs`] when there are no generation links at all, [`SystemError::Io`]
    /// when the directory exists but cannot be read.
    pub fn read(root: &Path) -> Result<Self, SystemError> {
        let entries = match std::fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(SystemError::NotNixOs {
                    detail: format!("{} does not exist", root.display()),
                });
            }
            Err(source) => {
                return Err(SystemError::Io {
                    path: root.to_path_buf(),
                    source,
                });
            }
        };
        let mut generations = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(number) = parse_generation_number(name) else {
                continue;
            };
            let path = entry.path();
            let created_at = std::fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .ok()
                .map(DateTime::<Utc>::from);
            generations.push(SystemGeneration {
                number,
                kernel: read_kernel(&path),
                release: read_release(&path),
                path,
                created_at,
                active: false,
            });
        }
        if generations.is_empty() {
            return Err(SystemError::NotNixOs {
                detail: format!("{} holds no system generations", root.display()),
            });
        }
        generations.sort_by(|left, right| right.number.cmp(&left.number));

        // The active generation is whatever the `system` link resolves to. Reading the link is
        // better than assuming the highest number: `--rollback` creates a new generation from an
        // old one, and a profile can be rolled back without a new number.
        let current = std::fs::read_link(root.join("system"))
            .ok()
            .and_then(|target| {
                target
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(parse_generation_number)
            });
        let running_release = read_release(&root.join("system"));
        for generation in &mut generations {
            generation.active = Some(generation.number) == current;
        }
        Ok(Self {
            generations,
            current,
            running_release,
        })
    }

    /// The newest generation.
    #[must_use]
    pub fn newest(&self) -> Option<&SystemGeneration> {
        self.generations.first()
    }

    /// Look up a generation by number.
    #[must_use]
    pub fn get(&self, number: u64) -> Option<&SystemGeneration> {
        self.generations
            .iter()
            .find(|generation| generation.number == number)
    }
}

/// Parse `system-42-link`.
fn parse_generation_number(name: &str) -> Option<u64> {
    let rest = name.strip_prefix("system-")?;
    let digits = rest.strip_suffix("-link")?;
    digits.parse().ok()
}

fn read_release(generation: &Path) -> Option<String> {
    let path = generation.join("nixos-version");
    std::fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn read_kernel(generation: &Path) -> Option<String> {
    // `<generation>/kernel` is a symlink to the kernel the generation boots.
    let path = generation.join("kernel");
    let target = std::fs::read_link(&path).ok()?;
    target
        .file_name()
        .and_then(|name| name.to_str())
        .map(std::string::ToString::to_string)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    fn layout(dir: &Path, generations: &[u64]) {
        for number in generations {
            let path = dir.join(format!("system-{number}-link"));
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join("nixos-version"), format!("24.11.{number}\n")).unwrap();
        }
    }

    #[test]
    fn reads_generations_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        layout(dir.path(), &[1, 2, 3]);
        std::os::unix::fs::symlink(dir.path().join("system-2-link"), dir.path().join("system"))
            .unwrap();
        let state = SystemState::read(dir.path()).unwrap();
        let numbers: Vec<u64> = state
            .generations
            .iter()
            .map(|generation| generation.number)
            .collect();
        assert_eq!(numbers, vec![3, 2, 1]);
        assert_eq!(state.current, Some(2));
        assert_eq!(state.running_release.as_deref(), Some("24.11.2"));
        let active: Vec<u64> = state
            .generations
            .iter()
            .filter(|generation| generation.active)
            .map(|generation| generation.number)
            .collect();
        assert_eq!(active, vec![2]);
    }

    #[test]
    fn a_directory_without_generations_is_not_nixos() {
        let dir = tempfile::tempdir().unwrap();
        let error = SystemState::read(dir.path()).unwrap_err();
        assert!(matches!(error, SystemError::NotNixOs { .. }));
    }

    #[test]
    fn a_missing_directory_is_not_nixos() {
        let error = SystemState::read(Path::new("/nonexistent/nexa-test")).unwrap_err();
        assert!(matches!(error, SystemError::NotNixOs { .. }));
    }

    #[test]
    fn unrelated_links_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        layout(dir.path(), &[7]);
        std::fs::create_dir_all(dir.path().join("profile-9-link")).unwrap();
        std::fs::create_dir_all(dir.path().join("system-not-a-number-link")).unwrap();
        let state = SystemState::read(dir.path()).unwrap();
        assert_eq!(state.generations.len(), 1);
        assert_eq!(
            state.current, None,
            "no `system` link means nothing is active"
        );
    }

    #[test]
    fn the_newest_generation_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        layout(dir.path(), &[4, 11]);
        let state = SystemState::read(dir.path()).unwrap();
        assert_eq!(state.newest().map(|g| g.number), Some(11));
        assert_eq!(
            state.get(4).map(|g| g.release.clone()),
            Some(Some("24.11.4".into()))
        );
        assert!(state.get(99).is_none());
    }
}
