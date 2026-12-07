//! Manifest validation rules.

use std::collections::BTreeSet;

use crate::diagnostic::{Diagnostic, DiagnosticCode, Severity};
use crate::error::ManifestError;
use crate::license::LicenseFamily;
use crate::manifest::{Channel, Dependency, DependencyKind, Manifest, SourceKind};

/// Result of a successful validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationOutcome {
    /// Non-fatal diagnostics, in document order.
    pub diagnostics: Vec<Diagnostic>,
}

impl ValidationOutcome {
    /// Warnings and infos only.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Whether any warning was produced.
    #[must_use]
    pub fn has_warnings(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == Severity::Warning)
    }
}

const MAX_NAME: usize = 120;
const MAX_DESCRIPTION: usize = 500;
const MAX_KEYWORDS: usize = 32;
const MAX_SYSTEMS: usize = 32;

/// Validate a manifest against all documented invariants.
///
/// # Errors
/// Returns [`ManifestError::Invalid`] when any error-severity diagnostic is produced.
pub fn validate(manifest: &Manifest) -> Result<ValidationOutcome, ManifestError> {
    let mut out = Vec::new();
    validate_package(manifest, &mut out);
    validate_compatibility(manifest, &mut out);
    validate_dependencies(manifest, &mut out);
    validate_build(manifest, &mut out);
    validate_metadata(manifest, &mut out);

    if out.iter().any(Diagnostic::is_error) {
        return Err(ManifestError::Invalid { diagnostics: out });
    }
    Ok(ValidationOutcome { diagnostics: out })
}

fn validate_package(manifest: &Manifest, out: &mut Vec<Diagnostic>) {
    let pkg = &manifest.package;

    if pkg.name.trim().is_empty() {
        out.push(Diagnostic::error(
            DiagnosticCode::EmptyField,
            "package.name",
            "display name must not be empty",
        ));
    } else if pkg.name.chars().count() > MAX_NAME {
        out.push(Diagnostic::error(
            DiagnosticCode::FieldTooLong,
            "package.name",
            format!("display name must be at most {MAX_NAME} characters"),
        ));
    } else if !pkg.name.chars().next().is_some_and(char::is_uppercase) {
        out.push(
            Diagnostic::warning(
                DiagnosticCode::NameConvention,
                "package.name",
                "display names conventionally start with a capital letter",
            )
            .with_suggestion(format!("use `{}`", capitalise(&pkg.name))),
        );
    }

    if pkg.description.trim().is_empty() {
        out.push(Diagnostic::error(
            DiagnosticCode::EmptyField,
            "package.description",
            "description must not be empty",
        ));
    } else if pkg.description.chars().count() > MAX_DESCRIPTION {
        out.push(Diagnostic::error(
            DiagnosticCode::FieldTooLong,
            "package.description",
            format!("description must be at most {MAX_DESCRIPTION} characters"),
        ));
    } else if pkg.description.contains('\n') {
        out.push(Diagnostic::warning(
            DiagnosticCode::NameConvention,
            "package.description",
            "description should be a single line",
        ));
    }

    for (field, url) in [
        ("package.homepage", pkg.homepage.as_deref()),
        ("package.source_url", pkg.source_url.as_deref()),
    ] {
        let Some(raw) = url else { continue };
        check_url(field, raw, out);
    }

    if pkg.version.build.is_empty()
        && pkg.version.pre.is_empty()
        && pkg.version.major == 0
        && pkg.version.minor == 0
        && pkg.version.patch == 0
    {
        out.push(
            Diagnostic::warning(
                DiagnosticCode::VersionSyntax,
                "package.version",
                "version 0.0.0 is unusual for a published package",
            )
            .with_suggestion("use the upstream release version"),
        );
    }

    if manifest.repository.channel == Channel::Stable
        && manifest.build.unfree
        && pkg.license.family() != LicenseFamily::Restricted
    {
        out.push(Diagnostic::warning(
            DiagnosticCode::LicenseUnknown,
            "build.unfree",
            "`unfree` is set but the declared licence is not a restricted one",
        ));
    }
}

fn check_url(field: &str, raw: &str, out: &mut Vec<Diagnostic>) {
    match raw.parse::<url::Url>() {
        Err(_) => out.push(Diagnostic::error(
            DiagnosticCode::UrlSyntax,
            field,
            format!("`{raw}` is not a valid absolute URL"),
        )),
        Ok(url) if url.scheme() != "https" => out.push(Diagnostic::error(
            DiagnosticCode::UrlInsecure,
            field,
            format!("`{raw}` must use https (found `{}`)", url.scheme()),
        )),
        Ok(_) => {}
    }
}

fn validate_compatibility(manifest: &Manifest, out: &mut Vec<Diagnostic>) {
    let systems = &manifest.compatibility.systems;
    if systems.is_empty() {
        out.push(Diagnostic::error(
            DiagnosticCode::NoSystems,
            "compatibility.systems",
            "at least one target system is required",
        ));
    }
    if systems.len() > MAX_SYSTEMS {
        out.push(Diagnostic::error(
            DiagnosticCode::FieldTooLong,
            "compatibility.systems",
            format!("at most {MAX_SYSTEMS} systems may be listed"),
        ));
    }
    let mut seen = BTreeSet::new();
    for system in systems {
        if !is_valid_system(system) {
            out.push(
                Diagnostic::error(
                    DiagnosticCode::SystemSyntax,
                    "compatibility.systems",
                    format!("`{system}` is not in `arch-os` form"),
                )
                .with_suggestion("use e.g. `x86_64-linux` or `aarch64-linux`"),
            );
        }
        if !seen.insert(system) {
            out.push(Diagnostic::error(
                DiagnosticCode::DuplicateSystem,
                "compatibility.systems",
                format!("`{system}` is listed more than once"),
            ));
        }
    }
}

fn is_valid_system(system: &str) -> bool {
    // Nix system strings: <cpu>-<os>[-<abi>] with a restricted alphabet.
    let parts: Vec<&str> = system.split('-').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return false;
    }
    parts.iter().all(|p| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    })
}

fn validate_dependencies(manifest: &Manifest, out: &mut Vec<Diagnostic>) {
    let mut seen = BTreeSet::new();
    for (index, dep) in manifest.dependencies.iter().enumerate() {
        let path = format!("dependencies[{index}]");
        if dep.id == manifest.package.id {
            let code = if dep.kind == DependencyKind::Conflict {
                DiagnosticCode::ConflictSelfReference
            } else {
                DiagnosticCode::DependencySelfReference
            };
            out.push(Diagnostic::error(
                code,
                &path,
                "a package cannot depend on or conflict with itself",
            ));
        }
        let key = (dep.id.clone(), dep.kind);
        if !seen.insert(key) {
            out.push(Diagnostic::error(
                DiagnosticCode::DependencyDuplicate,
                &path,
                format!("duplicate {} entry for `{}`", kind_name(dep.kind), dep.id),
            ));
        }
        if let Some(req) = &dep.version {
            if let Err(err) = parse_requirement(req) {
                out.push(
                    Diagnostic::error(
                        DiagnosticCode::VersionSyntax,
                        format!("{path}.version"),
                        format!("`{req}` is not a valid version requirement: {err}"),
                    )
                    .with_suggestion("use e.g. `>=1.2, <2`"),
                );
            }
        }
        if dep.kind == DependencyKind::Conflict && dep.version.is_some() {
            out.push(Diagnostic::warning(
                DiagnosticCode::VersionSyntax,
                format!("{path}.version"),
                "conflicts apply to the whole package; the version requirement is ignored",
            ));
        }
    }
}

fn parse_requirement(raw: &str) -> Result<(), String> {
    let mut any = false;
    for part in raw.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err("empty requirement component".into());
        }
        any = true;
        // Validate by translating a single comparator into a semver range.
        let upper = if part.starts_with(['>', '<', '=', '~', '^']) || part.starts_with('*') {
            part.to_string()
        } else {
            format!("={part}")
        };
        semver::VersionReq::parse(&upper).map_err(|e| e.to_string())?;
    }
    if any {
        Ok(())
    } else {
        Err("no requirement given".into())
    }
}

const fn kind_name(kind: DependencyKind) -> &'static str {
    match kind {
        DependencyKind::Runtime => "runtime dependency",
        DependencyKind::Build => "build dependency",
        DependencyKind::Optional => "optional dependency",
        DependencyKind::Conflict => "conflict",
    }
}

fn validate_build(manifest: &Manifest, out: &mut Vec<Diagnostic>) {
    let build = &manifest.build;
    if build.backend != "nix" {
        out.push(
            Diagnostic::error(
                DiagnosticCode::BuildBackendIncomplete,
                "build.backend",
                format!("unknown backend `{}`", build.backend),
            )
            .with_suggestion("schema 1 supports only `nix`"),
        );
    }
    if build.attribute.trim().is_empty() {
        out.push(Diagnostic::error(
            DiagnosticCode::AttributeSyntax,
            "build.attribute",
            "attribute must not be empty",
        ));
    } else if !is_attribute_path(&build.attribute) {
        out.push(
            Diagnostic::error(
                DiagnosticCode::AttributeSyntax,
                "build.attribute",
                format!("`{}` is not a valid Nix attribute path", build.attribute),
            )
            .with_suggestion("use dot-separated identifiers, e.g. `python3Packages.requests`"),
        );
    }
    if build.flake.is_local() {
        out.push(
            Diagnostic::warning(
                DiagnosticCode::FlakeUnpinned,
                "build.flake",
                "local path flakes are for development only and cannot be published",
            )
            .with_suggestion("pin a commit or tarball before submitting"),
        );
    }
    for (index, source) in build.sources.iter().enumerate() {
        let path = format!("build.sources[{index}]");
        if !source.hash.starts_with("sha256-") && !source.hash.starts_with("sha256:") {
            out.push(Diagnostic::error(
                DiagnosticCode::SourceIncomplete,
                format!("{path}.hash"),
                "source hash must be an SRI sha256 hash",
            ));
        }
        if source.kind == SourceKind::Git && source.rev.is_none() {
            out.push(Diagnostic::error(
                DiagnosticCode::SourceIncomplete,
                format!("{path}.rev"),
                "git sources must pin a revision",
            ));
        }
        check_url(&format!("{path}.url"), &source.url, out);
    }
    for (key, value) in &build.locked_inputs {
        if value.trim().is_empty() {
            out.push(Diagnostic::error(
                DiagnosticCode::SourceIncomplete,
                format!("build.locked_inputs.{key}"),
                "locked input has an empty revision",
            ));
        }
    }
}

fn is_attribute_path(attr: &str) -> bool {
    !attr.is_empty()
        && attr.split('.').all(|seg| {
            let mut chars = seg.chars();
            chars
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '\'')
        })
}

fn validate_metadata(manifest: &Manifest, out: &mut Vec<Diagnostic>) {
    let meta = &manifest.metadata;
    if meta.maintainer.trim().is_empty() {
        out.push(Diagnostic::error(
            DiagnosticCode::EmptyField,
            "metadata.maintainer",
            "maintainer must not be empty",
        ));
    }
    if meta.categories.is_empty() {
        out.push(Diagnostic::warning(
            DiagnosticCode::CategoryUnknown,
            "metadata.categories",
            "no category listed; the package will only be reachable by search",
        ));
    }
    if meta.keywords.len() > MAX_KEYWORDS {
        out.push(Diagnostic::error(
            DiagnosticCode::FieldTooLong,
            "metadata.keywords",
            format!("at most {MAX_KEYWORDS} keywords may be listed"),
        ));
    }
    let mut seen = BTreeSet::new();
    for keyword in &meta.keywords {
        if !seen.insert(keyword.to_lowercase()) {
            out.push(Diagnostic::warning(
                DiagnosticCode::DependencyDuplicate,
                "metadata.keywords",
                format!("duplicate keyword `{keyword}`"),
            ));
        }
        if keyword.chars().any(char::is_whitespace) {
            out.push(Diagnostic::warning(
                DiagnosticCode::NameConvention,
                "metadata.keywords",
                format!("keyword `{keyword}` contains whitespace"),
            ));
        }
    }
    if let Some(def_license) = &meta.definition_license {
        if crate::license::License::parse(def_license).is_err() {
            out.push(Diagnostic::warning(
                DiagnosticCode::LicenseUnknown,
                "metadata.definition_license",
                format!("`{def_license}` is not a recognised licence identifier"),
            ));
        }
    }
}

fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + chars.as_str()
    })
}

/// Convenience used by `nexa-build`: check the manifest's id matches its directory name.
#[must_use]
pub fn id_matches_directory(id: &str, dir: &std::path::Path) -> bool {
    dir.file_name().and_then(|n| n.to_str()) == Some(id)
}

/// Dependency edges of a given kind.
pub fn deps_of<'a>(
    manifest: &'a Manifest,
    kind: DependencyKind,
) -> impl Iterator<Item = &'a Dependency> {
    manifest.dependencies.iter().filter(move |d| d.kind == kind)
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
    use crate::manifest::Manifest;

    fn base() -> Manifest {
        let toml = r#"
schema = 1
[package]
id = "hello"
name = "Hello"
version = "1.0.0"
description = "Prints a greeting."
license = "MIT"
homepage = "https://example.org/hello"
[compatibility]
systems = ["x86_64-linux", "aarch64-linux"]
[repository]
channel = "stable"
[build]
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "hello"
[metadata]
maintainer = "Nexa Test"
categories = ["development"]
"#;
        Manifest::from_toml_str(toml).unwrap()
    }

    #[test]
    fn baseline_is_valid_without_warnings() {
        let outcome = base().validate().unwrap();
        assert!(
            outcome.diagnostics().is_empty(),
            "{:?}",
            outcome.diagnostics()
        );
    }

    #[test]
    fn rejects_self_dependency() {
        let mut m = base();
        m.dependencies.push(Dependency {
            id: m.package.id.clone(),
            version: None,
            kind: DependencyKind::Runtime,
            reason: None,
        });
        let err = m.validate().unwrap_err();
        assert!(
            err.diagnostics()
                .iter()
                .any(|d| d.code == DiagnosticCode::DependencySelfReference)
        );
    }

    #[test]
    fn rejects_duplicate_system() {
        let mut m = base();
        m.compatibility.systems.push("x86_64-linux".into());
        assert!(m.validate().is_err());
    }

    #[test]
    fn rejects_invalid_system() {
        let mut m = base();
        m.compatibility.systems = vec!["lin ux".into()];
        assert!(m.validate().is_err());
    }

    #[test]
    fn rejects_http_homepage() {
        let mut m = base();
        m.package.homepage = Some("http://example.org".into());
        assert!(m.validate().is_err());
    }

    #[test]
    fn rejects_bad_attribute_path() {
        let mut m = base();
        m.build.attribute = "foo bar".into();
        assert!(m.validate().is_err());
    }

    #[test]
    fn warns_on_local_flake_but_is_valid() {
        let mut m = base();
        m.build.flake = crate::flake_ref::FlakeRef::parse("path:/tmp/x").unwrap();
        let outcome = m.validate().unwrap();
        assert!(outcome.has_warnings());
    }

    #[test]
    fn validates_version_requirements() {
        let mut m = base();
        m.dependencies.push(Dependency {
            id: "other".parse().unwrap(),
            version: Some(">=1.2, <2".into()),
            kind: DependencyKind::Runtime,
            reason: None,
        });
        assert!(m.validate().is_ok());

        let mut bad = m;
        bad.dependencies[0].version = Some(">>>1".into());
        assert!(bad.validate().is_err());
    }

    #[test]
    fn system_syntax_helper() {
        assert!(is_valid_system("x86_64-linux"));
        assert!(is_valid_system("aarch64-linux"));
        assert!(is_valid_system("armv7l-linux-gnueabihf"));
        assert!(!is_valid_system("windows"));
        assert!(!is_valid_system("x86_64-"));
        assert!(!is_valid_system("X86_64-linux"));
    }

    #[test]
    fn attribute_path_helper() {
        assert!(is_attribute_path("firefox"));
        assert!(is_attribute_path("python3Packages.requests"));
        assert!(is_attribute_path("foo-bar".replace('-', "_").as_str()));
        assert!(!is_attribute_path("foo-bar"));
        assert!(!is_attribute_path(""));
        assert!(!is_attribute_path(".leading"));
    }
}
