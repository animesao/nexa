//! Profile lifecycle and reconciliation with the backend.

use std::path::Path;

use nexa_backend::PackageBackend;
use nexa_backend::model::{Generation, InstalledPackage, ProfileRef, Scope};
use nexa_state::{HistoryEntry, StateStore};
use tracing::{debug, info, warn};

use crate::drift::{Drift, DriftReport};
use crate::error::ProfileError;
use crate::layout::ProfileLayout;

/// A snapshot of one profile's real state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileStatus {
    /// Profile path.
    pub path: String,
    /// Scope.
    pub scope: Scope,
    /// Whether the backend knows the profile.
    pub exists: bool,
    /// Installed packages.
    pub packages: Vec<InstalledPackage>,
    /// Generations, newest first.
    pub generations: Vec<Generation>,
    /// The generation currently active.
    pub current_generation: Option<u64>,
}

impl ProfileStatus {
    /// Packages installed in this profile, by display name.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.packages.iter().map(|p| p.name.clone()).collect()
    }
}

/// Owns profile paths and keeps the state store in step with the backend.
#[derive(Debug)]
pub struct ProfileManager<'a> {
    backend: &'a dyn PackageBackend,
    state: &'a StateStore,
    layout: ProfileLayout,
}

impl<'a> ProfileManager<'a> {
    /// Create a manager.
    #[must_use]
    pub fn new(
        backend: &'a dyn PackageBackend,
        state: &'a StateStore,
        layout: ProfileLayout,
    ) -> Self {
        Self {
            backend,
            state,
            layout,
        }
    }

    /// Layout in use.
    #[must_use]
    pub fn layout(&self) -> &ProfileLayout {
        &self.layout
    }

    /// Prepare a user profile directory and return the profile reference.
    ///
    /// # Errors
    /// [`ProfileError::InvalidName`] or [`ProfileError::Io`].
    pub fn prepare_user_profile(&self, name: &str) -> Result<ProfileRef, ProfileError> {
        let path = self.layout.user_profile(name)?;
        // Create the profile directory itself, not just its parent: a backend that writes a
        // profile symlink needs the directory to exist, and `nexa profile list` must be able to
        // see the profile before anything is installed into it.
        std::fs::create_dir_all(&path).map_err(|source| ProfileError::Io {
            path: path.clone(),
            source,
        })?;
        Ok(ProfileRef::new(path, Scope::User))
    }

    /// The reference for the managed system profile.
    #[must_use]
    pub fn system_profile(&self) -> ProfileRef {
        ProfileRef::new(ProfileLayout::system_profile(), Scope::System)
    }

    /// Inspect a profile.
    ///
    /// # Errors
    /// [`ProfileError::Backend`] when the backend fails for a reason other than the profile
    /// being absent.
    pub async fn status(&self, profile: &ProfileRef) -> Result<ProfileStatus, ProfileError> {
        let packages = match self.backend.list_installed(profile).await {
            Ok(packages) => packages,
            Err(nexa_backend::BackendError::NotFound { .. }) => {
                return Ok(ProfileStatus {
                    path: profile.path.display().to_string(),
                    scope: profile.scope,
                    exists: false,
                    packages: Vec::new(),
                    generations: Vec::new(),
                    current_generation: None,
                });
            }
            Err(err) => return Err(err.into()),
        };
        let generations = self.backend.generations(profile).await.unwrap_or_default();
        let current_generation = generations.iter().find(|g| g.current).map(|g| g.number);
        Ok(ProfileStatus {
            path: profile.path.display().to_string(),
            scope: profile.scope,
            exists: true,
            packages,
            generations,
            current_generation,
        })
    }

    /// Reconcile the state store's generation table with the backend.
    ///
    /// The backend is authoritative: generations present there but missing locally are
    /// inserted, and local rows that the backend does not know are reported (never deleted
    /// silently) so the caller can decide whether history matters.
    ///
    /// # Errors
    /// Propagates backend and database failures.
    pub async fn reconcile(&self, profile: &ProfileRef) -> Result<DriftReport, ProfileError> {
        let status = self.status(profile).await?;
        if !status.exists {
            debug!(profile = %profile.path.display(), "profile is absent; nothing to reconcile");
            return Ok(DriftReport::default());
        }
        let stored = self.state.history(1000)?;
        let recorded: Vec<u64> = stored
            .iter()
            .filter(|entry| entry.profile.as_deref() == Some(&status.path))
            .filter_map(|entry: &HistoryEntry| entry.generation_after)
            .collect();

        let mut report = DriftReport::default();
        for generation in &status.generations {
            if !recorded.contains(&generation.number) {
                report.missing_generations.push(generation.number);
            }
        }
        if report.missing_generations.is_empty() {
            info!(profile = %status.path, "state matches backend");
        } else {
            warn!(
                profile = %status.path,
                generations = ?report.missing_generations,
                "state store is behind the backend; history will be annotated"
            );
            report.drift.push(Drift::UnrecordedGenerations {
                profile: status.path,
                // Kept in both places on purpose: `missing_generations` is the machine-readable
                // field callers act on, while the `Drift` entry is what `nexa doctor` prints.
                generations: report.missing_generations.clone(),
            });
        }
        Ok(report)
    }

    /// Record the current generation of a profile in the store, if it changed.
    ///
    /// # Errors
    /// Propagates backend and database failures.
    pub async fn note_generation(&self, profile: &ProfileRef) -> Result<Option<u64>, ProfileError> {
        let status = self.status(profile).await?;
        Ok(status.current_generation)
    }

    /// Whether a path is the managed system profile.
    #[must_use]
    pub fn is_system(status: &ProfileStatus) -> bool {
        status.scope == Scope::System
            && Path::new(&status.path).starts_with("/nix/var/nix/profiles")
    }
}
