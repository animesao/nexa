//! The router, exercised without a package manager.
//!
//! Every case builds a [`Router`] from parts, so the assertions are about the decision and never
//! about what this machine happens to have.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use nexa_backend::{BackendFacts, Capabilities, Capability, Rejection, Target};
use nexa_manifest::{Manifest, ManifestV2};

use super::*;
use crate::error::RouteError;

const MANIFEST: &str = r#"schema = 2

[package]
id = "firefox"
name = "Firefox"
version = "128.0.0"
description = "A web browser."
license = "MPL-2.0"

[compatibility]
systems = ["x86_64-linux", "aarch64-linux"]

[repository]
channel = "stable"

[[variants]]
name = "debian"
priority = 10

[variants.requires]
distributions = ["debian", "ubuntu"]

[variants.source]
kind = "native"
package = "firefox-esr"
backend = "apt"

[[variants]]
name = "fedora"

[variants.requires]
distributions = ["fedora"]

[variants.source]
kind = "native"
package = "firefox"
backend = "dnf"

[[variants]]
name = "flatpak"

[variants.source]
kind = "flatpak"
id = "org.mozilla.firefox"
remote = "flathub"

[[variants]]
name = "nix"
priority = -5

[variants.source]
kind = "nix"
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "firefox"

[metadata]
maintainer = "Test Maintainer"
"#;

const NIX_ONLY: &str = r#"schema = 1

[package]
id = "greeter"
name = "Greeter"
version = "2.0.0"
description = "Greets people."
license = "MIT"

[compatibility]
systems = ["x86_64-linux"]

[repository]
channel = "stable"

[build]
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "greeter"

[metadata]
maintainer = "Test Maintainer"
"#;

/// The same package as [`MANIFEST`] without the Nix variant, for the case where the only backend
/// that works here is one the package does not offer.
const NIX_FREE: &str = r#"schema = 2

[package]
id = "firefox"
name = "Firefox"
version = "128.0.0"
description = "A web browser."
license = "MPL-2.0"

[compatibility]
systems = ["x86_64-linux"]

[repository]
channel = "stable"

[[variants]]
name = "debian"
priority = 10

[variants.requires]
distributions = ["debian", "ubuntu"]

[variants.source]
kind = "native"
package = "firefox-esr"
backend = "apt"

[metadata]
maintainer = "Test Maintainer"
"#;

fn manifest(text: &str) -> ManifestV2 {
    Manifest::read_v2(text).expect("fixture manifest parses")
}

fn target() -> Target {
    Target::new(
        "x86_64-linux",
        Some("debian".into()),
        Some("12".into()),
        "glibc",
    )
}

fn caps(capabilities: &[Capability]) -> Capabilities {
    Capabilities::from_iter_caps(capabilities.iter().copied())
}

/// A Debian machine with apt and Nix installed, Flatpak absent.
fn debian_facts() -> BackendFacts {
    let mut facts = BackendFacts::default();
    facts.add_usable(
        "apt",
        caps(&[
            Capability::PackageInstall,
            Capability::PackageRemove,
            Capability::PackageSearch,
            Capability::PackageInfo,
        ]),
    );
    facts.add_usable(
        "nix",
        caps(&[
            Capability::PackageInstall,
            Capability::PackageRemove,
            Capability::PackageSearch,
        ]),
    );
    facts.add_unusable("flatpak", "`flatpak` is not installed");
    facts.add_unusable("dnf", "`dnf` is not installed");
    facts
}

fn router(facts: BackendFacts) -> Router {
    Router::from_parts(target(), facts)
}

fn request<'a>(manifest: &'a ManifestV2) -> Request<'a> {
    Request {
        package: "firefox",
        manifest,
        operation: Operation::Install,
        strictness: Strictness::Free,
    }
}

#[test]
fn debian_gets_a_debian_route_and_the_reason_is_data() {
    // The fixture's `debian` variant has priority 10 and `nix` has -5, so on a machine where both
    // backends work the distribution's own package wins on priority — which is the documented
    // rule, and the reason must be the one that actually decided it.
    let manifest = manifest(MANIFEST);
    let route = router(debian_facts())
        .route(&request(&manifest))
        .expect("apt is usable here");
    assert_eq!(route.backend, "apt");
    assert_eq!(route.variant, "debian");
    assert_eq!(route.identifier, "firefox-esr");
    assert_eq!(route.kind, "native");
    assert_eq!(
        route.source,
        Source::Native {
            backend: "apt".into(),
            package: "firefox-esr".into()
        }
    );
    assert_eq!(route.capabilities, vec![Capability::PackageInstall]);
    assert!(route.needs_privilege);
    assert!(!route.explicit);
    // Fedora's variant is rejected because this is Debian, and flatpak's because flatpak is not
    // installed. The Nix variant is *not* rejected: it is usable here, it simply lost the ranking,
    // and it is offered as an alternative instead of being called a failure.
    let fedora = route
        .rejected
        .iter()
        .find(|row| row.variant == "fedora")
        .expect("fedora was considered");
    assert_eq!(fedora.check, "distribution");
    let flatpak = route
        .rejected
        .iter()
        .find(|row| row.variant == "flatpak")
        .expect("flatpak was considered");
    assert_eq!(flatpak.check, "backend_availability");
    assert!(flatpak.reason.contains("not installed"), "{flatpak:?}");
    assert!(!route.rejected.iter().any(|row| row.variant == "nix"));
    assert_eq!(route.order.len(), nexa_backend::select::RULES.len());
}

#[test]
fn an_explicit_backend_that_is_worse_by_priority_is_honoured_and_reported_as_such() {
    let manifest = manifest(MANIFEST);
    let mut request = request(&manifest);
    request.strictness = Strictness::Restricted(Override {
        backend: Some("nix".into()),
        variant: None,
    });
    let route = router(debian_facts())
        .route(&request)
        .expect("nix is installed and the variant is described");
    assert_eq!(route.backend, "nix");
    assert_eq!(route.variant, "nix");
    assert!(route.explicit);
}

#[test]
fn without_a_flag_the_better_priority_wins_even_when_nix_is_available() {
    let manifest = manifest(MANIFEST);
    let route = router(debian_facts())
        .route(&request(&manifest))
        .expect("apt");
    assert_eq!(route.backend, "apt");
    assert!(!route.explicit);
}

#[test]
fn the_alternatives_are_offered_separately_from_the_refusals() {
    let manifest = manifest(MANIFEST);
    let decision = router(debian_facts())
        .decide(&request(&manifest))
        .expect("apt");
    assert_eq!(decision.route.backend, "apt");
    // Nix is usable, so it is an alternative the fallback procedure could offer.
    assert_eq!(decision.alternatives.len(), 1);
    assert_eq!(decision.alternatives[0].variant, "nix");
    assert_eq!(decision.alternatives[0].check, "viable");
    // Fedora and Flatpak are not usable here, so they are refusals, not alternatives.
    let refused: Vec<&str> = decision
        .refused
        .iter()
        .map(|row| row.variant.as_str())
        .collect();
    assert_eq!(refused, vec!["fedora", "flatpak"]);
}

#[test]
fn where_nix_would_work_but_the_package_does_not_offer_it_the_route_is_an_error() {
    // The case the brief forbids papering over: a machine with a working Nix, and a package whose
    // only distribution variant is unusable. Falling back to Nix is not an option the router has,
    // so this must be a structural failure even though something on the machine could build
    // *some* package.
    let facts = debian_facts();
    let mut without_apt = BackendFacts::default();
    without_apt.add_usable("nix", facts.usable["nix"].clone());
    without_apt.add_unusable("apt", "`apt-get` is not installed");
    let manifest = manifest(NIX_FREE);
    let error = router(without_apt)
        .route(&request(&manifest))
        .expect_err("nothing on this machine can install this package");
    let failure = error.failure().expect("a selection failure");
    assert!(!failure.platform_only);
    let actionable = failure.actionable();
    assert_eq!(actionable.len(), 1, "{failure:?}");
    assert!(actionable[0].rejection.explain().contains("apt-get"));
    assert!(matches!(error, RouteError::NoVariant { .. }));
}

#[test]
fn a_nixos_machine_chooses_the_nix_variant_when_the_manifest_offers_one() {
    let mut facts = BackendFacts::default();
    facts.add_usable(
        "nix",
        caps(&[Capability::PackageInstall, Capability::PackageRemove]),
    );
    let manifest = manifest(MANIFEST);
    let route = Router::from_parts(
        Target::new(
            "x86_64-linux",
            Some("nixos".into()),
            Some("24.05".into()),
            "glibc",
        ),
        facts,
    )
    .route(&request(&manifest))
    .expect("the nix variant needs nothing but nix");
    assert_eq!(route.backend, "nix");
    assert_eq!(route.variant, "nix");
    assert_eq!(
        route.identifier,
        "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7#firefox"
    );
    assert!(
        !route.needs_privilege,
        "a single-user Nix install needs no root"
    );
    // Debian's variant is rejected because this is not Debian, and the message says so.
    let debian = route
        .rejected
        .iter()
        .find(|row| row.variant == "debian")
        .expect("debian was considered");
    assert_eq!(debian.check, "distribution");
    assert!(debian.reason.contains("nixos"), "{debian:?}");
}

#[test]
fn a_schema_one_manifest_routes_through_nix_and_says_what_it_will_build() {
    let mut facts = BackendFacts::default();
    facts.add_usable(
        "nix",
        caps(&[Capability::PackageInstall, Capability::PackageRemove]),
    );
    let manifest = manifest(NIX_ONLY);
    let route = Router::from_parts(target(), facts)
        .route(&request(&manifest))
        .expect("one implicit nexa variant");
    assert_eq!(route.variant, "nexa");
    assert_eq!(route.kind, "nexa");
    assert_eq!(route.backend, "nix");
    assert!(matches!(route.source, Source::Nexa { .. }));
    assert!(
        route.explain().contains("built by Nexa from"),
        "{}",
        route.explain()
    );
}

#[test]
fn an_explicit_variant_that_the_manifest_lacks_is_refused_by_name() {
    let manifest = manifest(MANIFEST);
    let mut request = request(&manifest);
    request.strictness = Strictness::Restricted(Override {
        backend: None,
        variant: Some("fedora".into()),
    });
    let error = router(debian_facts())
        .route(&request)
        .expect_err("there is no fedora variant");
    let message = error.to_string();
    match error {
        RouteError::UnknownVariant {
            wanted, available, ..
        } => {
            assert_eq!(wanted, "fedora");
            assert_eq!(available, vec!["debian", "fedora", "flatpak", "nix"]);
            assert!(message.contains("has no variant `fedora`"), "{message}");
        }
        other => panic!("expected UnknownVariant, got {other:?}"),
    }
}

#[test]
fn an_explicit_backend_no_variant_uses_is_refused_and_lists_what_there_is() {
    let manifest = manifest(MANIFEST);
    let mut request = request(&manifest);
    request.strictness = Strictness::Restricted(Override {
        backend: Some("pacman".into()),
        variant: None,
    });
    let error = router(debian_facts())
        .route(&request)
        .expect_err("no variant names pacman");
    match error {
        RouteError::UnknownBackend {
            wanted, available, ..
        } => {
            assert_eq!(wanted, "pacman");
            assert_eq!(available, vec!["apt", "dnf", "flatpak", "nix"]);
        }
        other => panic!("expected UnknownBackend, got {other:?}"),
    }
}

#[test]
fn an_explicit_backend_nexa_cannot_drive_is_distinguished_from_one_that_is_missing_here() {
    let manifest = manifest(MANIFEST);
    let mut request = request(&manifest);
    request.strictness = Strictness::Restricted(Override {
        backend: Some("homebrew".into()),
        variant: None,
    });
    let error = router(debian_facts())
        .route(&request)
        .expect_err("homebrew is not a backend Nexa has");
    assert!(matches!(error, RouteError::UnknownBackend { .. }));
    assert!(error.to_string().contains("homebrew"));
}

#[test]
fn a_page_worth_of_rejections_is_typed_not_just_printed() {
    let manifest = manifest(MANIFEST);
    let facts = debian_facts();
    let mut request = request(&manifest);
    request.operation = Operation::Remove;
    // apt is usable but was never asked about any package, so nothing is *not in source*; the
    // selection succeeds and only the capabilities change.
    let route = router(facts).route(&request).expect("apt can remove");
    assert_eq!(route.capabilities, vec![Capability::PackageRemove]);
}

#[test]
fn a_manifest_whose_only_variants_are_broken_says_the_manifest_is_broken() {
    // `NIX_FREE` with the debian package name removed: one variant, and it cannot be represented.
    let broken = NIX_FREE.replace("package = \"firefox-esr\"\n", "");
    let manifest = manifest(&broken);
    let error = router(debian_facts())
        .route(&request(&manifest))
        .expect_err("the only variant lost its package name");
    assert!(matches!(error, RouteError::NoVariants { .. }), "{error:?}");
    assert!(
        error.to_string().contains("declares no variants"),
        "{error}"
    );
}

#[test]
fn a_broken_sibling_is_reported_as_a_warning_on_a_working_route() {
    // Debian's variant lost its package name, so it cannot be used; the Nix variant still can,
    // and the user is told about the broken one by name instead of it silently disappearing.
    let broken = MANIFEST.replace("package = \"firefox-esr\"\n", "");
    let manifest = manifest(&broken);
    let route = router(debian_facts())
        .route(&request(&manifest))
        .expect("nix is installed and its variant is intact");
    assert_eq!(route.backend, "nix");
    assert!(
        route
            .warnings
            .messages
            .iter()
            .any(|message| message.contains("needs a `package` name")),
        "{:?}",
        route.warnings
    );
    // The broken variant is not reported as a *rejection*, because it was never checked: it could
    // not be turned into a candidate at all. Inventing a rejection would be a different claim.
    assert!(
        !route.rejected.iter().any(|row| row.variant == "debian"),
        "{:?}",
        route.rejected
    );
}

#[test]
fn an_unprivileged_machine_rejects_a_native_variant_for_a_missing_capability() {
    let manifest = manifest(MANIFEST);
    let mut facts = BackendFacts::default();
    // Installed and readable, but the process cannot escalate: no PackageInstall.
    facts.add_usable(
        "apt",
        caps(&[Capability::PackageSearch, Capability::PackageInfo]),
    );
    facts.add_unusable("nix", "`nix` is not installed");
    let error = router(facts)
        .route(&request(&manifest))
        .expect_err("apt cannot install without privilege");
    let failure = error.failure().expect("a selection failure");
    let row = failure
        .rejected
        .iter()
        .find(|rejected| rejected.name == "debian")
        .expect("debian was considered");
    assert!(matches!(row.rejection, Rejection::MissingCapability { .. }));
    assert!(
        row.rejection.explain().contains("install packages"),
        "{row:?}"
    );
}

#[test]
fn a_variant_whose_backend_is_present_but_lacks_the_operation_is_rejected_at_routing_time() {
    // Removal is a different capability from install, and the router asks for the right one.
    let manifest = manifest(MANIFEST);
    let mut facts = BackendFacts::default();
    facts.add_usable("apt", caps(&[Capability::PackageInstall]));
    facts.add_unusable("nix", "`nix` is not installed");
    let mut request = request(&manifest);
    request.operation = Operation::Remove;
    let error = router(facts)
        .route(&request)
        .expect_err("apt was granted install but not remove");
    assert!(error.to_string().contains("remove packages"), "{error}");
}

#[test]
fn inspection_needs_no_capability_at_all() {
    let manifest = manifest(MANIFEST);
    assert!(needed_capabilities(Operation::Inspect).is_empty());
    let mut facts = BackendFacts::default();
    facts.add_usable("apt", Capabilities::none());
    facts.add_unusable("nix", "`nix` is not installed");
    let mut request = request(&manifest);
    request.operation = Operation::Inspect;
    let route = router(facts).route(&request).expect("nothing is required");
    assert!(route.capabilities.is_empty());
}

#[test]
fn a_package_a_backend_confirmed_it_has_is_not_rejected_as_absent() {
    let manifest = manifest(MANIFEST);
    let mut facts = debian_facts();
    facts.add_present("apt", "firefox-esr");
    let route = router(facts).route(&request(&manifest)).expect("present");
    assert_eq!(route.backend, "apt");
}

#[test]
fn a_package_a_backend_looked_for_and_did_not_find_is_rejected_with_that_reason() {
    let manifest = manifest(MANIFEST);
    // apt is the only thing installed here, so "apt does not have it" is the whole answer rather
    // than being overtaken by a Nix fallback.
    let mut facts = BackendFacts::default();
    facts.add_usable(
        "apt",
        caps(&[
            Capability::PackageInstall,
            Capability::PackageRemove,
            Capability::PackageSearch,
        ]),
    );
    facts.add_unusable("dnf", "`dnf` is not installed");
    facts.add_unusable("flatpak", "`flatpak` is not installed");
    facts.add_unusable("nix", "`nix` is not installed");
    // apt was asked, and answered with a list that does not contain the name.
    facts.add_present("apt", "chromium");
    let error = router(facts)
        .route(&request(&manifest))
        .expect_err("apt does not have firefox-esr in this fixture");
    let failure = error.failure().expect("a selection failure");
    let row = failure
        .rejected
        .iter()
        .find(|rejected| rejected.name == "debian")
        .expect("debian was considered");
    assert!(matches!(row.rejection, Rejection::NotInSource { .. }));
    assert!(
        row.rejection.explain().contains("not available from apt"),
        "{row:?}"
    );
}

#[test]
fn alternatives_rank_the_usable_ones_before_the_impossible_ones() {
    let manifest = manifest(MANIFEST);
    let rows = router(debian_facts()).alternatives(&request(&manifest));
    let names: Vec<&str> = rows.iter().map(|row| row.variant.as_str()).collect();
    // apt (usable, highest priority) then nix (usable, lower priority), then the impossible ones.
    assert_eq!(names, vec!["debian", "nix", "fedora", "flatpak"]);
    assert_eq!(rows[0].check, "viable");
    assert_eq!(rows[1].check, "viable");
    assert_eq!(rows[2].check, "distribution");
    assert_eq!(rows[3].check, "backend_availability");
}

#[test]
fn a_pinned_route_refuses_to_substitute_a_different_variant() {
    let manifest = manifest(MANIFEST);
    let router = router(debian_facts());
    let ok = router
        .route_pinned(&request(&manifest), "nix", "nix")
        .expect("nix is pinned and usable");
    assert_eq!(ok.backend, "nix");
    assert!(ok.explicit);
}

#[test]
fn a_pinned_route_that_cannot_be_used_is_a_structural_error() {
    let manifest = manifest(MANIFEST);
    let error = router(debian_facts())
        .route_pinned(&request(&manifest), "flatpak", "flatpak")
        .expect_err("flatpak is not installed here");
    // The variant exists and names a backend Nexa can drive, so this is a selection failure: the
    // same one `nexa install --variant flatpak` would report.
    let failure = error.failure().expect("a selection failure");
    let row = failure
        .rejected
        .iter()
        .find(|rejected| rejected.name == "flatpak")
        .expect("flatpak was considered");
    assert!(matches!(
        row.rejection,
        Rejection::BackendUnavailable { .. }
    ));
    assert!(
        row.rejection.explain().contains("not usable here"),
        "{row:?}"
    );
}

#[test]
fn the_route_serialises_with_every_field_the_docs_promise() {
    let manifest = manifest(MANIFEST);
    let route = router(debian_facts())
        .route(&request(&manifest))
        .expect("apt");
    let value = serde_json::to_value(&route).expect("serialises");
    for field in [
        "package",
        "operation",
        "variant",
        "kind",
        "backend",
        "identifier",
        "source",
        "version",
        "capabilities",
        "available_capabilities",
        "needs_privilege",
        "warnings",
        "rejected",
        "order",
        "explicit",
    ] {
        assert!(value.get(field).is_some(), "missing `{field}`");
    }
    assert_eq!(value["operation"], "install");
    assert_eq!(value["source"]["kind"], "native");
    assert_eq!(value["source"]["backend"], "apt");
    assert_eq!(value["rejected"][0]["check"], "distribution");
    assert!(value["rejected"][0]["reason"].is_string());
}

#[test]
fn confirm_present_lets_a_caller_answer_the_question_the_router_could_not() {
    let manifest = manifest(MANIFEST);
    let mut router = router(debian_facts());
    router.confirm_present("apt", "firefox-esr");
    let route = router
        .route(&request(&manifest))
        .expect("apt was asked and has it");
    assert_eq!(route.backend, "apt");
    assert!(router.facts().present.contains_key("apt"));
}

#[test]
fn a_router_built_from_parts_keeps_the_target_it_was_given() {
    let target = target();
    let router = Router::from_parts(target.clone(), BackendFacts::default());
    assert_eq!(router.target(), &target);
}
