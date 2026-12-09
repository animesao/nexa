//! The backend contract.

use async_trait::async_trait;

use crate::error::Result;
// Imported **only** so the doc links below resolve: every `# Errors` section on this trait names
// the variant a caller should match, and rustdoc can only resolve `[`BackendError::NotFound`]` if
// the type is in scope. rustc's unused-import check does not count intra-doc links, hence the
// allow - removing it would silently break thirty links that only `cargo doc` checks.
#[allow(unused_imports)]
use crate::error::BackendError;
use crate::model::{
    AppliedChange, AttributeCandidate, AttributeQuery, BackendIdentity, BuildOutput, BuildRequest,
    Generation, InstallRequest, InstalledPackage, PackageInfo, ProfileRef, ProgressSink,
    RealisationReport, RemoveRequest, RollbackRequest, StorePath, StoreVerification,
};

/// Everything Nexa needs from a package backend.
///
/// Implementations must be safe to share across tasks (`Send + Sync`) and must never
/// require elevated privileges for query operations. Mutating operations take a
/// [`ProfileRef`] and are expected to be atomic at the profile level: either the new
/// generation exists and is active, or the previously active generation is untouched.
#[async_trait]
pub trait PackageBackend: Send + Sync + std::fmt::Debug {
    /// Name of this backend, e.g. `nix`.
    fn name(&self) -> &'static str;

    /// Probe the backend and report its identity and reachability.
    ///
    /// # Errors
    /// Returns [`BackendError::NotInstalled`] when the backend executable is missing.
    async fn identify(&self) -> Result<BackendIdentity>;

    /// Evaluate one attribute without building it.
    ///
    /// # Errors
    /// Returns [`BackendError::NotFound`] when the attribute does not exist.
    async fn package_info(&self, query: &AttributeQuery) -> Result<PackageInfo>;

    /// Probe a set of candidate attributes, returning the ones that evaluate.
    ///
    /// Failures for individual candidates are reported as absent, not as errors, so the
    /// resolver can choose among them.
    async fn find_attributes(&self, query: &AttributeQuery) -> Result<Vec<AttributeCandidate>>;

    /// Realise a derivation, using binary caches when allowed.
    ///
    /// # Errors
    /// Returns [`BackendError::CommandFailed`] on build failure; the active profile is not
    /// touched by this operation.
    async fn build(&self, request: &BuildRequest, sink: &dyn ProgressSink) -> Result<BuildOutput>;

    /// Report the size of a realised store path, without copying it.
    ///
    /// # Errors
    /// Returns [`BackendError::NotFound`] when the path is not in the store.
    async fn realise(&self, path: &StorePath) -> Result<RealisationReport>;

    /// Create a new profile generation containing exactly `existing ∪ packages`.
    ///
    /// The implementation must not activate a partial result.
    ///
    /// # Errors
    /// Returns [`BackendError::CommandFailed`] if the profile cannot be switched.
    async fn install(
        &self,
        request: &InstallRequest,
        sink: &dyn ProgressSink,
    ) -> Result<AppliedChange>;

    /// Create a new profile generation without `packages`.
    ///
    /// # Errors
    /// Returns [`BackendError::NotFound`] if a package is not present in the profile.
    async fn remove(&self, request: &RemoveRequest) -> Result<AppliedChange>;

    /// List packages currently present in a profile.
    ///
    /// # Errors
    /// Returns [`BackendError::NotFound`] if the profile does not exist.
    async fn list_installed(&self, profile: &ProfileRef) -> Result<Vec<InstalledPackage>>;

    /// List the generations of a profile, newest first.
    ///
    /// # Errors
    /// Returns [`BackendError::NotFound`] if the profile does not exist.
    async fn generations(&self, profile: &ProfileRef) -> Result<Vec<Generation>>;

    /// Roll a profile back to a generation and return the generation now active.
    ///
    /// # Errors
    /// Returns [`BackendError::NotFound`] when the target generation does not exist.
    async fn rollback(&self, request: &RollbackRequest) -> Result<u64>;

    /// The locked inputs a flake resolves to, when the backend can report them.
    ///
    /// Publication records these next to the build so a published package can be audited against
    /// the inputs it was built from. Backends without a lockfile concept return an empty map.
    ///
    /// # Errors
    /// Whatever asking the backend failed with.
    async fn locked_inputs(
        &self,
        _flake: &str,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        Ok(std::collections::BTreeMap::new())
    }

    /// Verify the integrity of the given store paths.
    ///
    /// # Errors
    /// Only fails when verification itself cannot run; damage is reported in the result.
    async fn verify(&self, paths: &[StorePath]) -> Result<StoreVerification>;

    /// Delete unreachable store paths, reporting how much space was reclaimed.
    ///
    /// Must never remove paths reachable from any profile or garbage-collector root.
    ///
    /// # Errors
    /// Returns [`BackendError::CommandFailed`] when the collector refuses.
    async fn collect_garbage(&self) -> Result<u64>;
}

/// Extension point for backends that can describe their store directory.
pub trait StoreLocation {
    /// The store directory this backend operates on.
    fn store_dir(&self) -> Option<&std::path::Path>;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::error::BackendError;
    use crate::testing::NullBackend;

    #[tokio::test]
    async fn null_backend_reports_its_name_and_identity() {
        let backend = NullBackend::default();
        assert_eq!(backend.name(), "null");
        let id = backend.identify().await.unwrap();
        assert!(id.reachable);
    }

    #[tokio::test]
    async fn null_backend_errors_on_missing_profile() {
        let backend = NullBackend::default();
        let profile = ProfileRef::new("/nonexistent/profile", crate::model::Scope::User);
        assert!(matches!(
            backend.list_installed(&profile).await,
            Err(BackendError::NotFound { .. })
        ));
    }
}
