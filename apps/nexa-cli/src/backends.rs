//! Assembling the backends this machine has, and what each can do.
//!
//! One place decides which adapter answers to a backend name, so `nexa backend list`, `nexa
//! platform capabilities` and `nexa doctor` cannot disagree with each other. Capability lists come
//! from the same code the adapters use, never from a second table that could drift.

use nexa_backend::{Capabilities, Capability, SystemBackend};
use nexa_backend_apps::{FlatpakBackend, SnapBackend};
use nexa_backend_native::{Journal, ManagerBackend, NativeBackendConfig, backend_for};
use nexa_platform::BackendId;

/// Capabilities for a backend without constructing an adapter that might spawn anything.
///
/// This is what `nexa platform capabilities` and `nexa backend info` print, and it is the same
/// computation the adapters perform, so the list cannot drift from behaviour.
#[must_use]
pub fn capabilities_for(backend: BackendId) -> Vec<Capability> {
    match backend {
        BackendId::Nix => nix_capabilities(),
        BackendId::Flatpak => capabilities_of(FlatpakBackend::new()),
        BackendId::Snap => capabilities_of(SnapBackend::new()),
        BackendId::AppImage => appimage_capabilities(),
        native => nexa_backend_native::spec_for(native).map_or_else(Vec::new, |spec| {
            spec.capabilities_for(true).iter().collect()
        }),
    }
}

/// The capabilities of an adapter that implements `SystemBackend`.
fn capabilities_of(backend: impl SystemBackend) -> Vec<Capability> {
    backend.capabilities().iter().collect()
}

/// What the Nix backend does for a *distribution* purpose.
///
/// The Nix backend implements the artifact contract rather than `SystemBackend`, so its list is
/// stated here to sit next to the others. It includes rollback because Nix generations really do
/// roll back, and `SystemGenerationManagement` because that is the one thing Nexa must never
/// pretend a distribution manager can do.
fn nix_capabilities() -> Vec<Capability> {
    Capabilities::from_iter_caps([
        Capability::PackageSearch,
        Capability::PackageInfo,
        Capability::PackageInstall,
        Capability::PackageRemove,
        Capability::PackageUpgrade,
        Capability::PackageVerification,
        Capability::TransactionHistory,
        Capability::Rollback,
        Capability::OfflineOperations,
        Capability::SystemGenerationManagement,
        Capability::DryRun,
    ])
    .iter()
    .collect()
}

/// AppImage files are Nexa's own store: install, remove, verify, list, and no network once the
/// file is on disk. There is no repository to manage and no upgrade path Nexa pretends to have.
fn appimage_capabilities() -> Vec<Capability> {
    Capabilities::from_iter_caps([
        Capability::PackageInstall,
        Capability::PackageRemove,
        Capability::PackageVerification,
        Capability::TransactionHistory,
        Capability::OfflineOperations,
    ])
    .iter()
    .collect()
}

/// Construct the adapter for a backend, when Nexa has one.
#[must_use]
pub fn adapter(backend: BackendId, privileged: bool) -> Option<Box<dyn SystemBackend>> {
    adapter_with_journal(backend, privileged, None)
}

/// Construct the adapter for a backend, journalling changes to `journal` when one is given.
///
/// The journal lives in the CLI rather than in the adapter because its location is a user-facing
/// path (`<state dir>/journal`), and a backend should not know where a user's state lives.
#[must_use]
pub fn adapter_with_journal(
    backend: BackendId,
    privileged: bool,
    journal: Option<&std::path::Path>,
) -> Option<Box<dyn SystemBackend>> {
    match backend {
        // Nix is driven through `nexa-backend-nix` and `PackageBackend`, which is a much larger
        // contract; AppImage is Nexa's own store. Neither is a `SystemBackend`.
        BackendId::Nix | BackendId::AppImage => None,
        BackendId::Flatpak => Some(Box::new(FlatpakBackend::new())),
        BackendId::Snap => Some(Box::new(SnapBackend::new())),
        native => {
            let mut config = NativeBackendConfig::for_host(privileged);
            if let Some(dir) = journal {
                config.engine.journal = Some(Journal::at(dir));
            }
            backend_for(native, &config)
                .map(|manager: ManagerBackend| Box::new(manager) as Box<dyn SystemBackend>)
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn every_backend_has_a_capability_list() {
        for backend in BackendId::all() {
            let capabilities = capabilities_for(*backend);
            assert!(!capabilities.is_empty(), "{backend} has no capabilities");
        }
    }

    #[test]
    fn only_nix_claims_system_generations_and_it_has_rollback() {
        let generations: Vec<&str> = BackendId::all()
            .iter()
            .filter(|backend| {
                capabilities_for(**backend).contains(&Capability::SystemGenerationManagement)
            })
            .map(|backend| backend.as_str())
            .collect();
        assert_eq!(generations, vec!["nix"]);
        assert!(capabilities_for(BackendId::Nix).contains(&Capability::Rollback));
    }

    #[test]
    fn rollback_is_claimed_only_where_nexa_can_drive_it() {
        let with_rollback: Vec<&str> = BackendId::all()
            .iter()
            .filter(|backend| capabilities_for(**backend).contains(&Capability::Rollback))
            .map(|backend| backend.as_str())
            .collect();
        // Nix generations, because `nexa rollback` performs one. Nothing else: dnf and zypper have
        // an undo of their own, but `SystemBackend` has no rollback method, so claiming it would
        // advertise a command no code path can reach (D-043).
        assert_eq!(with_rollback, vec!["nix"]);
    }

    #[test]
    fn capability_lists_are_sorted_and_deduplicated() {
        for backend in BackendId::all() {
            let capabilities = capabilities_for(*backend);
            let mut sorted = capabilities.clone();
            sorted.sort();
            sorted.dedup();
            assert_eq!(capabilities, sorted, "{backend}");
        }
    }

    #[test]
    fn adapters_exist_exactly_for_the_backends_that_implement_the_system_contract() {
        for backend in BackendId::all() {
            let has_adapter = adapter(*backend, false).is_some();
            match backend {
                BackendId::Nix | BackendId::AppImage => assert!(!has_adapter, "{backend}"),
                _ => assert!(has_adapter, "{backend} has no adapter"),
            }
        }
    }
}
