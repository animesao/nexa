//! Turning what the machine reported into what the selector reasons about.
//!
//! Two conversions, and one of them is the interesting one:
//!
//! - [`target_of`] is a mechanical copy of `nexa-platform`'s detection into
//!   [`nexa_backend::select::Target`]. It **prefers the detected platform** over the compile-time
//!   triple, because the question is "what can run here", not "what was this binary built for".
//! - [`facts_of`] is where honesty lives. A backend is *usable* only when detection found its
//!   tools; the capabilities claimed are the adapter's own set, intersected with what this process
//!   may do. A backend that is installed but cannot write (an unprivileged process, no elevator)
//!   is reported usable with its read capabilities and is then rejected by the *capability* rule
//!   rather than the availability rule — which is the message a user needs.

use nexa_backend::{BackendFacts, Capabilities, Capability, SystemBackend as _, Target};
use nexa_backend_apps::{FlatpakBackend, SnapBackend};
use nexa_platform::{BackendId, Platform, PlatformReport};

/// The capabilities each backend claims, as the adapters themselves compute them.
///
/// This is the same information `nexa backend info` prints; it is duplicated here as a function
/// rather than a table so the router can be tested without constructing an adapter. A caller that
/// wants the adapters' own answer must ask the adapters - there is no injection point here, and an
/// earlier version of this sentence linked to a `FactSource` type that was never written.
#[must_use]
pub fn claimed_capabilities(backend: BackendId, privileged: bool) -> Capabilities {
    match backend {
        // The artifact backend. It rolls back because Nix generations really do, and it can manage
        // whole-system generations, which no distribution manager can.
        BackendId::Nix => Capabilities::from_iter_caps([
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
        ]),
        // The adapters are constructed, not spawned: `new()` only records the program name, and
        // `capabilities()` is a constant on both. Asking them is what keeps the router from
        // carrying a second copy of the answer.
        BackendId::Flatpak => FlatpakBackend::new().capabilities(),
        BackendId::Snap => SnapBackend::new().capabilities(),
        // Nexa is the manager here: it writes the file, checks the digest and removes it again.
        // There is no repository, so nothing to search or refresh, and no upgrade path Nexa
        // pretends to have.
        BackendId::AppImage => Capabilities::from_iter_caps([
            Capability::PackageInstall,
            Capability::PackageRemove,
            Capability::PackageVerification,
            Capability::TransactionHistory,
            Capability::OfflineOperations,
        ]),
        native => nexa_backend_native::spec_for(native)
            .map_or_else(Capabilities::none, |spec| spec.capabilities_for(privileged)),
    }
}

/// The system string a `Target` should carry.
///
/// `nexa-platform` derives it from the host architecture; `nexa-cli`'s `Context::system` uses the
/// compile-time triple. They agree on every machine Nexa is tested on, and disagree exactly when a
/// binary is running under emulation or in a chroot for another architecture — which is precisely
/// when the detected answer is the truthful one.
#[must_use]
pub fn system_of(platform: &Platform) -> String {
    platform.system()
}

/// The target described by the machine.
#[must_use]
pub fn target_of(platform: &Platform) -> Target {
    Target::new(
        system_of(platform),
        platform.distribution.id.clone(),
        platform.distribution.version_id.clone(),
        platform.libc.family.to_string(),
    )
}

/// The facts the selector needs, from detection alone.
///
/// `present` stays empty: this function cannot ask a backend anything. A caller that *has* asked
/// (`nexa install` does, for the identifiers it is about to use) adds to the map it gets back.
#[must_use]
pub fn facts_of(report: &PlatformReport) -> BackendFacts {
    let platform = &report.platform;
    let privileged = platform.privilege.is_root;
    let mut facts = BackendFacts::default();
    for manager in &platform.managers {
        match &manager.unavailable {
            None => facts.add_usable(
                manager.backend.as_str(),
                claimed_capabilities(manager.backend, privileged),
            ),
            Some(why) => facts.add_unusable(manager.backend.as_str(), why.clone()),
        }
    }
    // AppImage needs no tool, so discovery always finds it "available" in the sense of "Nexa can do
    // it". It is still listed explicitly: a backend the selector cannot see is a backend it will
    // silently never choose, which is worse than choosing it and explaining why not.
    facts.add_usable(
        BackendId::AppImage.as_str(),
        claimed_capabilities(BackendId::AppImage, privileged),
    );
    facts
}

/// Backends a router may consider, in the order Nexa's documentation lists them.
///
/// A variant naming something outside this list is a manifest Nexa cannot honour, and the router
/// says so instead of quietly ignoring it.
#[must_use]
pub fn known_backends() -> Vec<&'static str> {
    BackendId::all().iter().map(|id| id.as_str()).collect()
}

/// Whether Nexa knows how to drive a backend name at all.
#[must_use]
pub fn is_known_backend(name: &str) -> bool {
    BackendId::parse(name).is_some()
}

/// Canonical names for the backends a manifest may name, for error messages.
#[must_use]
pub fn canonical(name: &str) -> Option<&'static str> {
    BackendId::parse(name).map(BackendId::as_str)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::*;
    use nexa_platform::Detector;

    fn live() -> PlatformReport {
        Detector::live().detect()
    }

    #[test]
    fn the_target_uses_the_detected_distribution() {
        let report = live();
        let target = target_of(&report.platform);
        assert_eq!(target.system, report.platform.system());
        assert_eq!(target.distribution, report.platform.distribution.id);
        assert_eq!(
            target.distro_version,
            report.platform.distribution.version_id
        );
        assert_eq!(target.libc, report.platform.libc.family.to_string());
    }

    #[test]
    fn every_backend_detection_found_appears_in_the_facts() {
        let report = live();
        let facts = facts_of(&report);
        for manager in &report.platform.managers {
            let name = manager.backend.as_str();
            assert!(
                facts.usable.contains_key(name) || facts.unusable.contains_key(name),
                "{name} is neither usable nor unusable"
            );
        }
    }

    #[test]
    fn appimage_is_always_usable_because_nexa_is_its_manager() {
        let facts = facts_of(&live());
        assert!(facts.usable.contains_key("appimage"));
        assert!(!facts.usable["appimage"].has(Capability::PackageSearch));
        assert!(facts.usable["appimage"].has(Capability::PackageInstall));
    }

    #[test]
    fn a_nix_variant_is_reachable_on_a_machine_detection_found_nix_on() {
        let report = live();
        let facts = facts_of(&report);
        let nix = report
            .platform
            .managers
            .iter()
            .find(|manager| manager.backend == BackendId::Nix)
            .expect("nix is always listed");
        assert_eq!(
            facts.usable.contains_key("nix"),
            nix.available(),
            "the selector must see nix exactly when detection did"
        );
    }

    #[test]
    fn capabilities_are_not_claimed_for_a_manager_that_needs_root_when_the_process_has_none() {
        let unprivileged = claimed_capabilities(BackendId::Apt, false);
        assert!(!unprivileged.has(Capability::PackageInstall));
        assert!(unprivileged.has(Capability::PackageSearch));
        let privileged = claimed_capabilities(BackendId::Apt, true);
        assert!(privileged.has(Capability::PackageInstall));
    }

    #[test]
    fn every_known_backend_has_a_name_and_a_capability_set() {
        for name in known_backends() {
            assert!(is_known_backend(name), "{name}");
            let id = BackendId::parse(name).expect("round trip");
            assert!(!claimed_capabilities(id, true).is_empty(), "{name}");
            assert_eq!(canonical(name), Some(id.as_str()));
        }
        assert_eq!(canonical("apt-get"), Some("apt"));
        assert_eq!(canonical("yum"), Some("dnf"));
        assert!(canonical("rpm2cpio").is_none());
    }
}
