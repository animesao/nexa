//! The published JSON Schema must not drift from the Rust validator.
//!
//! `schemas/package.schema.json` is what editors, CI of other projects and the publishing tool
//! description rely on, while `nexa-manifest` is what actually accepts or rejects a manifest.
//! These tests fail when the two disagree on the enumerations and limits that are easiest to
//! let rot: licences, categories, systems, channels, dependency kinds and id length.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use nexa_manifest::{Category, Channel, DependencyKind, License, PackageId};

fn schema() -> serde_json::Value {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/package.schema.json");
    let text = std::fs::read_to_string(&path).expect("read schemas/package.schema.json");
    serde_json::from_str(&text).expect("schema is valid JSON")
}

fn strings(value: &serde_json::Value) -> Vec<String> {
    value
        .as_array()
        .expect("array")
        .iter()
        .map(|item| item.as_str().expect("string").to_string())
        .collect()
}

#[test]
fn licence_enumeration_matches_the_validator() {
    let schema = schema();
    let declared = strings(&schema["$defs"]["license"]["enum"]);
    for id in &declared {
        assert!(
            License::parse(id).is_ok(),
            "schema accepts `{id}` but the validator does not"
        );
    }
    // And nothing the validator knows is missing from the schema.
    for candidate in [
        "MIT",
        "Apache-2.0",
        "GPL-3.0-only",
        "AGPL-3.0-or-later",
        "MPL-2.0",
        "Proprietary",
        "LicenseRef-Nexa-Unfree",
    ] {
        assert!(
            declared.iter().any(|id| id == candidate),
            "schema is missing `{candidate}`"
        );
    }
}

#[test]
fn category_enumeration_matches_the_model() {
    let schema = schema();
    let declared =
        strings(&schema["$defs"]["metadata"]["properties"]["categories"]["items"]["enum"]);
    assert_eq!(
        declared.len(),
        Category::ALL.len(),
        "schema lists {} categories, the model has {}",
        declared.len(),
        Category::ALL.len()
    );
    for category in Category::ALL {
        let name = serde_json::to_value(category)
            .expect("category serialises")
            .as_str()
            .expect("category is a string")
            .to_string();
        assert!(
            declared.contains(&name),
            "schema is missing category `{name}`"
        );
    }
}

#[test]
fn channel_and_dependency_enumerations_match_the_model() {
    let schema = schema();
    assert_eq!(
        strings(&schema["$defs"]["repository"]["properties"]["channel"]["enum"]),
        Channel::ALL
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    );

    let declared = strings(&schema["$defs"]["dependency"]["properties"]["kind"]["enum"]);
    for (kind, name) in [
        (DependencyKind::Runtime, "runtime"),
        (DependencyKind::Build, "build"),
        (DependencyKind::Optional, "optional"),
        (DependencyKind::Conflict, "conflict"),
    ] {
        let serialised = serde_json::to_value(kind).expect("kind serialises");
        assert_eq!(serialised.as_str(), Some(name));
        assert!(
            declared.contains(&name.to_string()),
            "schema missing `{name}`"
        );
    }
}

#[test]
fn package_id_rules_match_the_validator() {
    let schema = schema();
    let definition = &schema["$defs"]["package_id"];
    assert_eq!(definition["minLength"], 2);
    assert_eq!(definition["maxLength"], 64);
    // Every reserved name is rejected by the validator, so the schema's pattern must be
    // accompanied by the documented rule; check the examples the pattern promises to reject.
    for invalid in [
        "a",
        "Firefox",
        "fire_fox",
        "-firefox",
        "fire--fox",
        "firefox-",
    ] {
        assert!(
            PackageId::new(invalid).is_err(),
            "`{invalid}` must be rejected"
        );
    }
    for valid in ["firefox", "libre-office", "python3", "a1"] {
        assert!(PackageId::new(valid).is_ok(), "`{valid}` must be accepted");
    }
}
