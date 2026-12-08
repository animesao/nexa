//! Validation for schema-2 variants, and the migration helper that rewrites a schema-1 manifest
//! without changing anything a publisher meant.
//!
//! The rules exist because a variant is a *claim about another system's package manager*. A
//! `native` variant without a backend, or with a backend Nexa has never heard of, is a claim Nexa
//! cannot check and must not publish: the whole point of naming the backend is to make the claim
//! explicit.

use std::collections::BTreeSet;

use crate::diagnostic::{Diagnostic, DiagnosticCode};
use crate::manifest::{Manifest, ManifestV2, SourceKindV2, Variant};

/// Backends a `native` variant may name. Unknown names are rejected rather than ignored: a typo
/// would otherwise silently select a variant that no backend can realise.
pub const NATIVE_BACKENDS: &[&str] = &["apt", "dnf", "pacman", "zypper", "apk", "xbps", "portage"];

/// libc families a variant may require.
pub const LIBC_FAMILIES: &[&str] = &["glibc", "musl"];

/// Longest variant name, and the alphabet, matching package ids closely enough to be predictable.
const MAX_VARIANT_NAME: usize = 48;

/// Check every variant of a schema-2 manifest.
///
/// Returns diagnostics rather than an error so a publisher sees *all* problems at once; the caller
/// turns error-severity diagnostics into a refusal.
#[must_use]
pub fn validate_variants(manifest: &ManifestV2) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let variants = manifest.all_variants();
    if variants.is_empty() {
        out.push(Diagnostic::error(
            DiagnosticCode::NoVariants,
            "variants",
            "a package needs at least one way of being provided (`[[variants]]` or `[build]`)",
        ));
        return out;
    }
    let mut names = BTreeSet::new();
    for (index, variant) in variants.iter().enumerate() {
        let path = format!("variants[{index}]");
        check_name(variant, &path, &mut names, &mut out);
        check_source(variant, index, &mut out);
        check_requirements(variant, &path, &mut out);
    }
    check_duplicates(&variants, &mut out);
    out
}

/// Whether a manifest needs variants at all (schema 2) or is a plain schema-1 document.
#[must_use]
pub fn needs_variants(manifest: &Manifest) -> bool {
    manifest.schema.0 >= crate::schema::VARIANTS_SCHEMA
}

fn check_name(
    variant: &Variant,
    path: &str,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<Diagnostic>,
) {
    let name = variant.name.trim();
    if name.is_empty() {
        out.push(Diagnostic::error(
            DiagnosticCode::EmptyField,
            format!("{path}.name"),
            "a variant needs a name so it can be referred to in an explanation",
        ));
        return;
    }
    if name.chars().count() > MAX_VARIANT_NAME {
        out.push(Diagnostic::error(
            DiagnosticCode::FieldTooLong,
            format!("{path}.name"),
            format!("variant names must be at most {MAX_VARIANT_NAME} characters"),
        ));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        out.push(
            Diagnostic::error(
                DiagnosticCode::NameConvention,
                format!("{path}.name"),
                "variant names use lowercase letters, digits and '-'",
            )
            .with_suggestion(format!(
                "use `{}`",
                name.to_ascii_lowercase().replace([' ', '_'], "-")
            )),
        );
    }
    if !seen.insert(name.to_string()) {
        out.push(Diagnostic::error(
            DiagnosticCode::VariantDuplicateName,
            format!("{path}.name"),
            format!("`{name}` is used by more than one variant"),
        ));
    }
}

fn check_source(variant: &Variant, index: usize, out: &mut Vec<Diagnostic>) {
    let path = format!("variants[{index}].source");
    match variant.source.kind {
        SourceKindV2::Native => {
            let package = variant.source.package.as_deref().unwrap_or_default().trim();
            let backend = variant.source.backend.as_deref().unwrap_or_default().trim();
            if package.is_empty() {
                out.push(
                    Diagnostic::error(
                        DiagnosticCode::NativeVariantIncomplete,
                        format!("{path}.package"),
                        "a native variant must name the package, in the backend's own vocabulary",
                    )
                    .with_suggestion("package = \"firefox-esr\""),
                );
            } else if package.starts_with('-')
                || package.contains('/')
                || package.contains('\n')
                || package.contains(' ')
            {
                // The name is passed to a package manager as one argv element. These characters
                // would still be one element, but a leading `-` could be read as a flag by a
                // manager that is laxer than it should be, and `/` cannot be a package name.
                out.push(Diagnostic::error(
                    DiagnosticCode::NativeVariantIncomplete,
                    format!("{path}.package"),
                    format!("`{package}` is not a valid package name"),
                ));
            }
            if backend.is_empty() {
                out.push(
                    Diagnostic::error(
                        DiagnosticCode::NativeVariantIncomplete,
                        format!("{path}.backend"),
                        "a native variant must name the backend that resolves `package`; the same \
                         name means different software in different package managers",
                    )
                    .with_suggestion("backend = \"apt\""),
                );
            } else if !NATIVE_BACKENDS.contains(&backend) {
                out.push(
                    Diagnostic::error(
                        DiagnosticCode::NativeBackendUnknown,
                        format!("{path}.backend"),
                        format!("`{backend}` is not a backend Nexa can drive"),
                    )
                    .with_suggestion(format!("one of: {}", NATIVE_BACKENDS.join(", "))),
                );
            }
            if variant.source.flake.is_some() || variant.source.attribute.is_some() {
                out.push(Diagnostic::warning(
                    DiagnosticCode::VariantRedundantField,
                    path,
                    "a native variant ignores `flake` and `attribute`",
                ));
            }
        }
        SourceKindV2::Nix => {
            if variant
                .source
                .flake
                .as_deref()
                .unwrap_or_default()
                .trim()
                .is_empty()
            {
                out.push(Diagnostic::error(
                    DiagnosticCode::VariantIncomplete,
                    format!("{path}.flake"),
                    "a nix variant must name a flake",
                ));
            }
            if variant
                .source
                .attribute
                .as_deref()
                .unwrap_or_default()
                .trim()
                .is_empty()
            {
                out.push(Diagnostic::error(
                    DiagnosticCode::VariantIncomplete,
                    format!("{path}.attribute"),
                    "a nix variant must name an attribute",
                ));
            }
        }
        SourceKindV2::Nexa => {
            if manifest_build_missing(variant) {
                out.push(Diagnostic::error(
                    DiagnosticCode::VariantIncomplete,
                    path,
                    "a nexa variant needs a `[build]` section or an explicit `flake`/`attribute`",
                ));
            }
        }
        SourceKindV2::Flatpak => {
            let id = variant.source.id.as_deref().unwrap_or_default();
            if !id.contains('.') || id.chars().any(char::is_whitespace) {
                out.push(
                    Diagnostic::error(
                        DiagnosticCode::VariantIncomplete,
                        format!("{path}.id"),
                        format!(
                            "`{id}` is not a Flatpak application id (e.g. org.mozilla.firefox)"
                        ),
                    )
                    .with_suggestion("id = \"org.mozilla.firefox\""),
                );
            }
            if variant
                .source
                .remote
                .as_deref()
                .unwrap_or_default()
                .trim()
                .is_empty()
            {
                out.push(
                    Diagnostic::warning(
                        DiagnosticCode::VariantIncomplete,
                        format!("{path}.remote"),
                        "no remote is named; Nexa will not enable Flathub for you, so the user \
                         must already have one configured",
                    )
                    .with_suggestion("remote = \"flathub\""),
                );
            }
        }
        SourceKindV2::Snap => {
            if variant
                .source
                .id
                .as_deref()
                .unwrap_or_default()
                .trim()
                .is_empty()
            {
                out.push(Diagnostic::error(
                    DiagnosticCode::VariantIncomplete,
                    format!("{path}.id"),
                    "a snap variant must name the snap",
                ));
            }
        }
        SourceKindV2::Appimage => {
            match variant.source.url.as_deref() {
                None => out.push(Diagnostic::error(
                    DiagnosticCode::VariantIncomplete,
                    format!("{path}.url"),
                    "an appimage variant must name the artifact URL",
                )),
                Some(url) => {
                    if !url.starts_with("https://") {
                        out.push(Diagnostic::error(
                            DiagnosticCode::UrlInsecure,
                            format!("{path}.url"),
                            "an AppImage must be fetched over https",
                        ));
                    }
                }
            }
            if variant
                .source
                .hash
                .as_deref()
                .unwrap_or_default()
                .trim()
                .is_empty()
            {
                out.push(
                    Diagnostic::error(
                        DiagnosticCode::VariantIncomplete,
                        format!("{path}.hash"),
                        "an AppImage must declare a digest; Nexa refuses an artifact it cannot check",
                    )
                    .with_suggestion("hash = \"sha256-<base64>\""),
                );
            }
        }
    }
}

fn manifest_build_missing(variant: &Variant) -> bool {
    variant
        .source
        .flake
        .as_deref()
        .unwrap_or_default()
        .is_empty()
        && variant
            .source
            .attribute
            .as_deref()
            .unwrap_or_default()
            .is_empty()
        && variant.name == "nexa"
}

fn check_requirements(variant: &Variant, path: &str, out: &mut Vec<Diagnostic>) {
    for libc in &variant.requires.libc {
        if !LIBC_FAMILIES.contains(&libc.as_str()) {
            out.push(
                Diagnostic::error(
                    DiagnosticCode::VariantIncomplete,
                    format!("{path}.requires.libc"),
                    format!("`{libc}` is not a libc family Nexa knows"),
                )
                .with_suggestion(format!("one of: {}", LIBC_FAMILIES.join(", "))),
            );
        }
    }
    let kind = variant.source.kind;
    for backend in &variant.requires.backends {
        // A variant that names a backend other than the one its source implies can never be
        // selected: the selector checks `source.kind`'s backend first. Saying so at publish time
        // is cheaper than a package that mysteriously never installs.
        if let Some(expected) = native_backend(kind)
            && backend != expected
            && kind == SourceKindV2::Native
            && variant.source.backend.as_deref() != Some(backend.as_str())
        {
            out.push(Diagnostic::error(
                DiagnosticCode::VariantBackendMismatch,
                format!("{path}.requires.backends"),
                format!(
                    "variant is a native package but requires backend `{backend}`, while its \
                     source names `{}`",
                    variant.source.backend.as_deref().unwrap_or("nothing")
                ),
            ));
            let _ = expected;
        }
    }
    for system in &variant.requires.systems {
        let parts: Vec<&str> = system.split('-').collect();
        let valid = (2..=3).contains(&parts.len())
            && parts.iter().all(|part| {
                !part.is_empty()
                    && part
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            });
        if !valid {
            out.push(Diagnostic::error(
                DiagnosticCode::SystemSyntax,
                format!("{path}.requires.systems"),
                format!("`{system}` is not in `arch-os` form"),
            ));
        }
    }
}

fn native_backend(kind: SourceKindV2) -> Option<&'static str> {
    match kind {
        SourceKindV2::Native => Some("native"),
        _ => None,
    }
}

fn check_duplicates(variants: &[Variant], out: &mut Vec<Diagnostic>) {
    // Two variants of the same kind and the same identity are the same variant written twice.
    let mut seen: BTreeSet<(SourceKindV2, String)> = BTreeSet::new();
    for (index, variant) in variants.iter().enumerate() {
        let identity = match variant.source.kind {
            SourceKindV2::Native => format!(
                "{}:{}",
                variant.source.backend.as_deref().unwrap_or(""),
                variant.source.package.as_deref().unwrap_or("")
            ),
            SourceKindV2::Nix => format!(
                "{}:{}",
                variant.source.flake.as_deref().unwrap_or(""),
                variant.source.attribute.as_deref().unwrap_or("")
            ),
            SourceKindV2::Flatpak | SourceKindV2::Snap => {
                variant.source.id.clone().unwrap_or_default()
            }
            SourceKindV2::Appimage => variant.source.url.clone().unwrap_or_default(),
            SourceKindV2::Nexa => String::new(),
        };
        if identity.is_empty() {
            continue;
        }
        if !seen.insert((variant.source.kind, identity.clone())) {
            out.push(Diagnostic::error(
                DiagnosticCode::VariantDuplicate,
                format!("variants[{index}]"),
                format!(
                    "`{}` variant `{identity}` appears twice; one of them can never be chosen",
                    variant.source.kind
                ),
            ));
        }
    }
}

/// The schema-1 document equivalent to a schema-2 one, when one exists.
///
/// A schema-2 manifest with exactly its `nexa`/`[build]` variant is expressible in schema 1, and
/// this is what `nexa publish` uses to keep publishing to schema-1 repositories.
#[must_use]
pub fn to_schema_1(manifest: &ManifestV2) -> Option<Manifest> {
    let build = manifest.build.clone()?;
    // Any variant whose source is not a Nexa build has no schema 1 spelling, so the manifest
    // cannot be written down and read back unchanged. Refusing is the only lossless answer.
    if manifest
        .variants
        .iter()
        .any(|variant| variant.source.kind != SourceKindV2::Nexa)
    {
        return None;
    }
    Some(Manifest {
        schema: crate::SchemaVersion(1),
        package: manifest.package.clone(),
        compatibility: manifest.compatibility.clone(),
        repository: manifest.repository.clone(),
        dependencies: manifest.dependencies.clone(),
        build,
        metadata: manifest.metadata.clone(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::diagnostic::Severity;

    /// Whether any diagnostic is an error. A test-only helper: production code inspects the
    /// diagnostics `validate` returns rather than asking this question again.
    fn has_errors(diagnostics: &[Diagnostic]) -> bool {
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error)
    }

    const HEADER: &str = r#"schema = 2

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

[metadata]
maintainer = "Test Maintainer"
"#;

    fn v2(extra: &str) -> ManifestV2 {
        Manifest::read_v2(&format!("{HEADER}{extra}")).unwrap()
    }

    fn codes(manifest: &ManifestV2) -> Vec<DiagnosticCode> {
        validate_variants(manifest)
            .iter()
            .map(Diagnostic::code)
            .collect()
    }

    #[test]
    fn a_native_variant_needs_a_backend() {
        let manifest = v2(
            "\n[[variants]]\nname = \"debian\"\nsource = { kind = \"native\", package = \"firefox-esr\" }\n",
        );
        let diagnostics = validate_variants(&manifest);
        assert!(has_errors(&diagnostics));
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message().contains("must name the backend"))
        );
    }

    #[test]
    fn a_native_variant_with_a_backend_is_valid() {
        let manifest = v2(r#"
[[variants]]
name = "debian-12"
requires = { distributions = ["debian"], backends = ["apt"] }
source = { kind = "native", package = "firefox-esr", backend = "apt" }
"#);
        assert!(
            !has_errors(&validate_variants(&manifest)),
            "{:?}",
            validate_variants(&manifest)
        );
    }

    #[test]
    fn an_unknown_native_backend_is_refused() {
        let manifest = v2(r#"
[[variants]]
name = "odd"
source = { kind = "native", package = "firefox", backend = "yum-from-2003" }
"#);
        assert!(codes(&manifest).contains(&DiagnosticCode::NativeBackendUnknown));
    }

    #[test]
    fn a_native_package_name_cannot_look_like_a_flag_or_a_path() {
        for package in ["-oDpkg::Options", "a/b", "with space"] {
            let manifest = v2(&format!(
                "\n[[variants]]\nname = \"x\"\nsource = {{ kind = \"native\", package = \"{package}\", backend = \"apt\" }}\n"
            ));
            assert!(
                has_errors(&validate_variants(&manifest)),
                "{package} should be refused"
            );
        }
    }

    #[test]
    fn an_appimage_without_a_digest_or_https_is_refused() {
        let manifest = v2(
            "\n[[variants]]\nname = \"app\"\nsource = { kind = \"appimage\", url = \"http://x/y.AppImage\" }\n",
        );
        let found = codes(&manifest);
        assert!(found.contains(&DiagnosticCode::UrlInsecure));
        assert!(found.contains(&DiagnosticCode::VariantIncomplete));
    }

    #[test]
    fn a_flatpak_app_without_a_remote_warns_but_is_valid() {
        let manifest = v2(
            "\n[[variants]]\nname = \"flatpak\"\nsource = { kind = \"flatpak\", id = \"org.mozilla.firefox\" }\n",
        );
        let diagnostics = validate_variants(&manifest);
        assert!(!has_errors(&diagnostics));
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message().contains("will not enable Flathub"))
        );
    }

    #[test]
    fn duplicate_variant_names_and_identities_are_refused() {
        let manifest = v2(r#"
[[variants]]
name = "one"
source = { kind = "native", package = "firefox", backend = "apt" }

[[variants]]
name = "one"
source = { kind = "native", package = "firefox", backend = "apt" }
"#);
        let found = codes(&manifest);
        assert!(found.contains(&DiagnosticCode::VariantDuplicateName));
        assert!(found.contains(&DiagnosticCode::VariantDuplicate));
    }

    #[test]
    fn an_unknown_libc_family_is_refused() {
        let manifest = v2(r#"
[[variants]]
name = "static"
requires = { libc = ["uclibc"] }
source = { kind = "native", package = "x", backend = "apk" }
"#);
        assert!(has_errors(&validate_variants(&manifest)));
    }

    #[test]
    fn a_schema_1_manifest_gains_one_implicit_nexa_variant() {
        let text = r#"schema = 1

[package]
id = "hello"
name = "Hello"
version = "1.0.0"
description = "A tiny program."
license = "MIT"

[compatibility]
systems = ["x86_64-linux"]

[repository]
channel = "stable"

[build]
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "hello"

[metadata]
maintainer = "Test Maintainer"
"#;
        let manifest = Manifest::from_toml_str(text).unwrap();
        let variants = manifest.variants();
        assert_eq!(variants.len(), 1);
        let variant = variants.first().expect("one variant");
        assert_eq!(variant.source.kind, SourceKindV2::Nexa);
        assert_eq!(variant.source.attribute.as_deref(), Some("hello"));
        assert_eq!(variant.requires.systems, vec!["x86_64-linux"]);
        // And it validates through the schema-2 rules without complaint.
        assert!(!has_errors(&validate_variants(&manifest.to_v2())));
    }

    #[test]
    fn a_schema_1_manifest_still_reads_as_v2_and_back() {
        let text = r#"schema = 1

[package]
id = "hello"
name = "Hello"
version = "1.0.0"
description = "A tiny program."
license = "MIT"

[compatibility]
systems = ["x86_64-linux"]

[repository]
channel = "stable"

[build]
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "hello"

[metadata]
maintainer = "Test Maintainer"
"#;
        let v2 = Manifest::read_v2(text).unwrap();
        assert_eq!(v2.schema.0, 1);
        assert_eq!(v2.all_variants().len(), 1);
        let back = to_schema_1(&v2).unwrap();
        assert_eq!(back.package.id.as_str(), "hello");
        assert_eq!(back.build.attribute, "hello");
    }

    #[test]
    fn a_schema_1_manifest_without_build_is_refused_when_read_as_v2() {
        let text = HEADER.replace("schema = 2", "schema = 1");
        assert!(Manifest::read_v2(&text).is_err());
    }

    #[test]
    fn a_schema_2_manifest_with_only_other_variants_cannot_be_downgraded() {
        let manifest = v2(
            "\n[[variants]]\nname = \"native\"\nsource = { kind = \"native\", package = \"x\", backend = \"apt\" }\n",
        );
        assert!(to_schema_1(&manifest).is_none());
    }

    #[test]
    fn a_schema_3_manifest_fails_with_a_clear_version_error() {
        let text = HEADER.replace("schema = 2", "schema = 3");
        let error = Manifest::read_v2(&text).unwrap_err();
        assert!(
            error.to_string().contains("unsupported manifest schema 3"),
            "{error}"
        );
    }
}
