//! Manifest variants, as the selector sees them.
//!
//! This module is the only place where `nexa-manifest`'s vocabulary meets `nexa-backend`'s. It
//! lives here because `nexa-backend` deliberately does not depend on the package format, and
//! putting the conversion in the selector would have meant either a dependency the selector must
//! not have or a second selection implementation.
//!
//! The conversion is a mapping, not a decision: it copies constraints across, derives the
//! identifier each source kind actually addresses, and refuses a variant whose source cannot name
//! anything at all. Refusing is deliberate — a `native` variant with no package name, or an
//! `appimage` variant with no URL, is a manifest bug that would otherwise become a mysterious
//! "not in source" at install time.

use nexa_backend::Candidate;
use nexa_manifest::{ManifestV2, SourceKindV2, Variant};

/// Why a variant could not become a candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unrepresentable {
    /// Variant name.
    pub variant: String,
    /// What is wrong with it, phrased for a manifest author.
    pub reason: String,
}

impl std::fmt::Display for Unrepresentable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "variant `{}`: {}", self.variant, self.reason)
    }
}

/// Every variant of a manifest, as candidates plus the ones that could not be represented.
///
/// Takes the schema-2 view because that is the only type that can *carry* variants: a schema-1
/// document is read into it by `Manifest::read_v2` and gains its implicit `nexa` variant, so
/// both schemas arrive here as one list.
///
/// The second half of the pair is returned rather than dropped: a manifest with one broken variant
/// and one working one must still install, and the user must be able to see the broken one named
/// in `nexa info` rather than wonder why it never appears.
#[must_use]
pub fn candidates(manifest: &ManifestV2) -> (Vec<Candidate>, Vec<Unrepresentable>) {
    let variants = manifest.all_variants();
    let mut out = Vec::new();
    let mut broken = Vec::new();
    for variant in &variants {
        match candidate_of(variant) {
            Ok(candidate) => out.push(candidate),
            Err(reason) => broken.push(Unrepresentable {
                variant: variant.name.clone(),
                reason,
            }),
        }
    }
    (out, broken)
}

/// One variant, as a candidate.
///
/// # Errors
/// A human-readable reason when the source does not identify anything a backend could act on.
pub fn candidate_of(variant: &Variant) -> Result<Candidate, String> {
    let source = &variant.source;
    let backend = match source.kind {
        SourceKindV2::Nexa | SourceKindV2::Nix => "nix".to_string(),
        SourceKindV2::Native => {
            let backend = source
                .backend
                .as_ref()
                .ok_or_else(|| "a `native` variant must name its `backend`".to_string())?;
            backend.clone()
        }
        other => other.backend().to_string(),
    };
    let identifier = identifier_of(variant)?;
    Ok(Candidate {
        name: variant.name.clone(),
        kind: source.kind.as_str().to_string(),
        backend,
        identifier: Some(identifier),
        priority: variant.priority,
        systems: variant.requires.systems.clone(),
        distributions: variant.requires.distributions.clone(),
        min_distro_version: variant.requires.min_distro_version.clone(),
        libc: variant.requires.libc.clone(),
        backends: variant.requires.backends.clone(),
    })
}

/// The name a variant's source addresses, in that backend's vocabulary.
///
/// # Errors
/// When the source kind needs a field the manifest left out.
pub fn identifier_of(variant: &Variant) -> Result<String, String> {
    let source = &variant.source;
    let required = |field: &Option<String>, what: &str| {
        field
            .clone()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| format!("a `{}` variant needs {what}", source.kind.as_str()))
    };
    match source.kind {
        SourceKindV2::Nexa | SourceKindV2::Nix => {
            // A schema-1 manifest always has both; a schema-2 `nix` variant might name only a
            // flake, in which case the attribute is the package's own id.
            let flake = required(&source.flake, "a `flake`")?;
            match source.attribute.as_ref().filter(|a| !a.trim().is_empty()) {
                Some(attribute) => Ok(format!("{flake}#{attribute}")),
                None => Ok(flake),
            }
        }
        // The manager's own name wins over the catalogue id: `id` is Nexa's vocabulary and a
        // backend cannot resolve it.
        SourceKindV2::Native => source
            .package
            .clone()
            .or_else(|| source.id.clone())
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "a `native` variant needs a `package` name".to_string()),
        SourceKindV2::Flatpak | SourceKindV2::Snap => required(&source.id, "an `id`"),
        SourceKindV2::Appimage => required(&source.url, "a `url`"),
    }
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
    use nexa_manifest::Manifest;

    const SCHEMA_ONE: &str = r#"schema = 1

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

    const SCHEMA_TWO: &str = r#"schema = 2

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
name = "alpine"

[variants.requires]
min_distro_version = "3.18"
libc = ["musl"]

[variants.source]
kind = "native"
package = "firefox"
backend = "apk"

[[variants]]
name = "flatpak"

[variants.source]
kind = "flatpak"
id = "org.mozilla.firefox"

[metadata]
maintainer = "Test Maintainer"
"#;

    #[test]
    fn a_schema_one_manifest_becomes_one_nix_candidate() {
        let manifest = Manifest::read_v2(SCHEMA_ONE).unwrap();
        let (candidates, broken) = candidates(&manifest);
        assert!(broken.is_empty(), "{broken:?}");
        assert_eq!(candidates.len(), 1);
        let candidate = &candidates[0];
        assert_eq!(candidate.name, "nexa");
        assert_eq!(candidate.kind, "nexa");
        assert_eq!(candidate.backend, "nix");
        assert_eq!(
            candidate.identifier.as_deref(),
            Some("github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7#greeter")
        );
        assert_eq!(candidate.systems, vec!["x86_64-linux".to_string()]);
    }

    #[test]
    fn every_schema_two_variant_becomes_a_candidate_with_its_own_backend() {
        let manifest = Manifest::read_v2(SCHEMA_TWO).unwrap();
        let (candidates, broken) = candidates(&manifest);
        assert!(broken.is_empty(), "{broken:?}");
        let by_name: Vec<(&str, &str, Option<&str>)> = candidates
            .iter()
            .map(|c| (c.name.as_str(), c.backend.as_str(), c.identifier.as_deref()))
            .collect();
        assert_eq!(
            by_name,
            vec![
                ("debian", "apt", Some("firefox-esr")),
                ("alpine", "apk", Some("firefox")),
                ("flatpak", "flatpak", Some("org.mozilla.firefox")),
            ]
        );
        assert_eq!(
            candidates[0].distributions,
            vec!["debian".to_string(), "ubuntu".to_string()]
        );
        assert_eq!(candidates[1].min_distro_version.as_deref(), Some("3.18"));
        assert_eq!(candidates[1].libc, vec!["musl".to_string()]);
        assert_eq!(candidates[0].priority, 10);
    }

    #[test]
    fn a_native_variant_without_a_backend_is_refused_rather_than_guessed() {
        let manifest = Manifest::read_v2(&SCHEMA_TWO.replace("backend = \"apt\"\n", "")).unwrap();
        let (candidates, broken) = candidates(&manifest);
        assert_eq!(candidates.len(), 2, "{candidates:?}");
        assert_eq!(broken.len(), 1);
        assert_eq!(broken[0].variant, "debian");
        assert!(
            broken[0].reason.contains("must name its `backend`"),
            "{broken:?}"
        );
    }

    #[test]
    fn a_native_variant_without_a_package_name_is_refused() {
        let manifest =
            Manifest::read_v2(&SCHEMA_TWO.replace("package = \"firefox-esr\"\n", "")).unwrap();
        let (_, broken) = candidates(&manifest);
        assert_eq!(broken.len(), 1);
        assert!(
            broken[0].reason.contains("needs a `package` name"),
            "{broken:?}"
        );
    }

    #[test]
    fn a_flatpak_variant_without_an_id_is_refused() {
        let manifest =
            Manifest::read_v2(&SCHEMA_TWO.replace("id = \"org.mozilla.firefox\"\n", "")).unwrap();
        let (_, broken) = candidates(&manifest);
        assert_eq!(broken.len(), 1);
        assert!(broken[0].reason.contains("needs an `id`"), "{broken:?}");
    }
}
