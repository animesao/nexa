//! Plan construction, without a backend.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use nexa_backend::Capability;
use nexa_router::{Operation, RejectionRow, Route, Source, Warnings};

use super::*;

fn route(source: Source, operation: Operation) -> Route {
    let kind = match &source {
        Source::Nexa { .. } => "nexa",
        Source::Nix { .. } => "nix",
        Source::Native { .. } => "native",
        Source::Flatpak { .. } => "flatpak",
        Source::Snap { .. } => "snap",
        Source::Appimage { .. } => "appimage",
    };
    Route {
        package: "firefox".into(),
        operation,
        variant: "debian".into(),
        kind: kind.to_string(),
        backend: "apt".into(),
        identifier: "firefox-esr".into(),
        source,
        version: "128.0.0".into(),
        capabilities: vec![Capability::PackageInstall],
        available_capabilities: vec![Capability::PackageInstall],
        needs_privilege: true,
        warnings: Warnings::default(),
        rejected: vec![RejectionRow {
            variant: "flatpak".into(),
            check: "backend_availability".into(),
            reason: "backend `flatpak` is not usable here".into(),
        }],
        order: Vec::new(),
        explicit: false,
    }
}

fn native() -> Source {
    Source::Native {
        backend: "apt".into(),
        package: "firefox-esr".into(),
    }
}

#[test]
fn an_install_plan_names_the_package_the_backend_will_be_asked_for() {
    let plan = plan_for(&route(native(), Operation::Install), false).expect("a native route");
    assert_eq!(plan.changes.len(), 1);
    let change = &plan.changes[0];
    assert_eq!(change.action, PlanAction::Install);
    assert_eq!(change.identifier, "firefox-esr");
    assert_eq!(change.backend, "apt");
    assert!(
        change.command.contains("apt install firefox-esr"),
        "{}",
        change.command
    );
    assert!(change.command.contains("no shell"), "{}", change.command);
    assert_eq!(plan.backends, vec!["apt".to_string()]);
    assert!(plan.needs_privilege);
    assert!(!plan.dry_run);
    assert!(plan.verification.contains("must appear") || plan.verification.contains("appears"));
}

#[test]
fn the_plan_carries_the_reasons_the_route_recorded() {
    let plan = plan_for(&route(native(), Operation::Install), false).expect("a native route");
    assert_eq!(plan.rejected.len(), 1);
    assert_eq!(plan.rejected[0].variant, "flatpak");
}

#[test]
fn a_removal_plan_promises_to_check_for_absence() {
    let plan = plan_for(&route(native(), Operation::Remove), false).expect("a native route");
    assert_eq!(plan.changes[0].action, PlanAction::Remove);
    assert!(
        plan.verification.contains("is gone"),
        "{}",
        plan.verification
    );
}

#[test]
fn a_dry_run_plan_says_so_and_still_names_everything() {
    let plan = plan_for(&route(native(), Operation::Install), true).expect("a native route");
    assert!(plan.dry_run);
    assert!(plan.explain().contains("dry run"), "{}", plan.explain());
}

#[test]
fn a_nix_route_is_refused_by_this_path_with_a_reason_naming_the_variant() {
    let source = Source::Nexa {
        flake: "github:NixOS/nixpkgs/0000".into(),
        attribute: "firefox".into(),
    };
    let error =
        plan_for(&route(source, Operation::Install), false).expect_err("not a package name");
    match error {
        PlanError::WrongKind { kind, backend, .. } => {
            assert_eq!(kind, "nexa");
            assert_eq!(backend, "apt");
        }
        other => panic!("expected WrongKind, got {other:?}"),
    }
}

#[test]
fn an_appimage_route_is_refused_too() {
    let source = Source::Appimage {
        url: "https://example.invalid/x.AppImage".into(),
        hash: None,
    };
    let error =
        plan_for(&route(source, Operation::Install), false).expect_err("a file, not a name");
    assert!(matches!(error, PlanError::WrongKind { .. }));
}

#[test]
fn a_flatpak_route_is_allowed_because_an_application_id_is_a_name() {
    let source = Source::Flatpak {
        id: "org.mozilla.firefox".into(),
        remote: Some("flathub".into()),
    };
    let mut route = route(source, Operation::Install);
    route.backend = "flatpak".into();
    route.identifier = "org.mozilla.firefox".into();
    let plan = plan_for(&route, false).expect("flatpak is driven by name");
    assert_eq!(plan.changes[0].identifier, "org.mozilla.firefox");
}

#[test]
fn inspection_is_not_a_plan() {
    let error = plan_for(&route(native(), Operation::Inspect), false).expect_err("nothing to do");
    assert!(matches!(error, PlanError::WrongKind { .. }));
}

#[test]
fn a_plan_spanning_two_backends_is_refused_rather_than_split_silently() {
    let mut plan = plan_for(&route(native(), Operation::Install), false).expect("a native route");
    plan.backends = vec!["apt".into(), "flatpak".into()];
    let message = plan.single_backend().expect_err("two backends");
    assert!(message.contains("apt, flatpak"), "{message}");
    assert!(message.contains("one command per backend"), "{message}");
}

#[test]
fn a_single_backend_plan_reports_its_backend() {
    let plan = plan_for(&route(native(), Operation::Install), false).expect("a native route");
    assert_eq!(plan.single_backend().expect("one"), "apt");
}

#[test]
fn the_explanation_prints_the_backend_and_the_identifier() {
    let plan = plan_for(&route(native(), Operation::Install), false).expect("a native route");
    let text = plan.explain();
    assert!(text.contains("firefox-esr"), "{text}");
    assert!(text.contains("via apt"), "{text}");
    assert!(text.contains("needs root"), "{text}");
    assert!(text.contains("not chosen"), "{text}");
}

#[test]
fn the_plan_serialises_for_json_output() {
    let plan = plan_for(&route(native(), Operation::Install), false).expect("a native route");
    let value = serde_json::to_value(&plan).expect("serialises");
    for field in [
        "changes",
        "backends",
        "required",
        "needs_privilege",
        "dry_run",
        "rejected",
        "warnings",
        "verification",
    ] {
        assert!(value.get(field).is_some(), "missing `{field}`");
    }
    assert_eq!(value["changes"][0]["action"], "install");
    assert_eq!(value["changes"][0]["identifier"], "firefox-esr");
}

#[test]
fn an_empty_plan_explains_itself() {
    let plan = Plan {
        changes: Vec::new(),
        backends: Vec::new(),
        required: Vec::new(),
        needs_privilege: false,
        dry_run: false,
        rejected: Vec::new(),
        warnings: Vec::new(),
        verification: String::new(),
    };
    assert!(plan.is_empty());
    assert_eq!(plan.explain().trim(), "nothing to do");
}
