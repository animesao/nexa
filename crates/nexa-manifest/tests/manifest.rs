//! Integration tests for parsing, validation and round-tripping manifests.

// Tests may panic on failure; production code may not.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::useless_format,
    clippy::case_sensitive_file_extension_comparisons
)]

use nexa_manifest::{DiagnosticCode, MANIFEST_FILE_NAME, Manifest, ManifestError, Severity};

fn fixture(name: &str) -> String {
    format!("{}/{name}", env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn loads_and_validates_the_firefox_fixture() {
    let (manifest, outcome) =
        Manifest::load_validated(fixture(&format!("tests/fixtures/firefox.toml")))
            .expect("firefox fixture should be valid");
    assert_eq!(manifest.package.id.as_str(), "firefox");
    assert_eq!(manifest.package.version.to_string(), "128.0.0");
    assert_eq!(manifest.compatibility.systems.len(), 2);
    assert_eq!(manifest.dependencies.len(), 2);
    assert!(
        !outcome.has_warnings(),
        "unexpected warnings: {:?}",
        outcome.diagnostics()
    );
    assert!(MANIFEST_FILE_NAME.ends_with(".toml"));
}

#[test]
fn round_trips_through_toml() {
    let manifest = Manifest::load(fixture("tests/fixtures/firefox.toml")).unwrap();
    let text = manifest.to_toml_string().unwrap();
    let reparsed = Manifest::from_toml_str(&text).unwrap();
    assert_eq!(manifest, reparsed);
}

#[test]
fn rejects_unpinned_flake_reference() {
    let err = Manifest::load(fixture("tests/fixtures/broken-unpinned.toml")).unwrap_err();
    match err {
        ManifestError::Structure(message) => {
            assert!(
                message.contains("not pinned"),
                "unexpected message: {message}"
            );
        }
        other => panic!("expected Structure error, got {other:?}"),
    }
}

#[test]
fn rejects_newer_schema() {
    // Schema 2 is the current version and is read by every command; schema 3 does not exist yet, so
    // a manifest claiming it is refused rather than silently read as if it were schema 2.
    assert!(matches!(
        Manifest::from_toml_str("schema = 3\n"),
        Err(ManifestError::Schema { found: 3, .. })
    ));
}

#[test]
fn rejects_missing_schema() {
    assert!(matches!(
        Manifest::from_toml_str(""),
        Err(ManifestError::Structure(_))
    ));
}

#[test]
fn rejects_unknown_fields() {
    let text = r#"
schema = 1
[package]
id = "hello"
name = "Hello"
version = "1.0.0"
description = "d"
license = "MIT"
surprise = true
"#;
    assert!(matches!(
        Manifest::from_toml_str(text),
        Err(ManifestError::Structure(_))
    ));
}

#[test]
fn invalid_documents_report_structured_diagnostics() {
    let text = r#"
schema = 1
[package]
id = "hello"
name = "hello"
version = "1.0.0"
description = "Greeting."
license = "MIT"
homepage = "http://insecure.example"
[compatibility]
systems = []
[repository]
channel = "stable"
[build]
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "hello"
[metadata]
maintainer = "T"
"#;
    let manifest = Manifest::from_toml_str(text).unwrap();
    let err = manifest.validate().unwrap_err();
    let codes: Vec<DiagnosticCode> = err.diagnostics().iter().map(|d| d.code).collect();
    assert!(codes.contains(&DiagnosticCode::UrlInsecure));
    assert!(codes.contains(&DiagnosticCode::NoSystems));
    assert!(codes.contains(&DiagnosticCode::NameConvention));
    assert!(err.diagnostics().iter().all(|d| !d.path.is_empty()));
    // The name-convention issue is only a warning.
    let warning = err
        .diagnostics()
        .iter()
        .find(|d| d.code == DiagnosticCode::NameConvention)
        .expect("warning present");
    assert_eq!(warning.severity, Severity::Warning);
    assert!(warning.suggestion.is_some());
}

#[test]
fn diagnostics_serialise_for_tooling() {
    let manifest = Manifest::load(fixture("tests/fixtures/firefox.toml")).unwrap();
    let json = serde_json::to_string(&manifest).unwrap();
    assert!(json.contains("\"firefox\""));
}
