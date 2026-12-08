//! The `package.toml` data model.

use std::path::Path;

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::error::ManifestError;
use crate::flake_ref::FlakeRef;
use crate::id::PackageId;
use crate::license::License;
use crate::schema::SchemaVersion;
use crate::validate::{ValidationOutcome, validate};

/// Release channel a package is published to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    /// Reviewed, reproducible, recommended for daily use.
    Stable,
    /// Candidate for stable; may change.
    Testing,
    /// Newest revisions and experimental packages.
    Edge,
}

impl Channel {
    /// All channels, most conservative first.
    pub const ALL: &'static [Self] = &[Self::Stable, Self::Testing, Self::Edge];

    /// Parse a channel name.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "stable" => Some(Self::Stable),
            "testing" => Some(Self::Testing),
            "edge" => Some(Self::Edge),
            _ => None,
        }
    }

    /// Lowercase name as used in manifests and indexes.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Testing => "testing",
            Self::Edge => "edge",
        }
    }
}

impl std::fmt::Display for Channel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A package category, used for catalogue navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Category {
    /// Web browsers.
    Browser,
    /// Internet and networking clients.
    Internet,
    /// Development tooling.
    Development,
    /// Text and code editors.
    Editor,
    /// Graphics and design.
    Graphics,
    /// Audio and video.
    Multimedia,
    /// Office and documents.
    Office,
    /// Games.
    Games,
    /// System utilities.
    System,
    /// Security tooling.
    Security,
    /// Scientific and mathematical software.
    Science,
    /// Fonts.
    Fonts,
    /// Desktop environment components.
    Desktop,
}

impl Category {
    /// All known categories.
    pub const ALL: &'static [Self] = &[
        Self::Browser,
        Self::Internet,
        Self::Development,
        Self::Editor,
        Self::Graphics,
        Self::Multimedia,
        Self::Office,
        Self::Games,
        Self::System,
        Self::Security,
        Self::Science,
        Self::Fonts,
        Self::Desktop,
    ];
}

impl std::fmt::Display for Category {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::Browser => "browser",
            Self::Internet => "internet",
            Self::Development => "development",
            Self::Editor => "editor",
            Self::Graphics => "graphics",
            Self::Multimedia => "multimedia",
            Self::Office => "office",
            Self::Games => "games",
            Self::System => "system",
            Self::Security => "security",
            Self::Science => "science",
            Self::Fonts => "fonts",
            Self::Desktop => "desktop",
        };
        f.write_str(name)
    }
}

/// `[package]` — what the software is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    /// Unique, stable package identifier.
    pub id: PackageId,
    /// Human display name.
    pub name: String,
    /// Semantic version of the software.
    pub version: Version,
    /// One-line summary.
    pub description: String,
    /// SPDX licence expression.
    pub license: License,
    /// Project home page (absolute https URL).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    /// Upstream source repository URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
}

/// `[compatibility]` — where the package can be installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compatibility {
    /// Systems in `arch-os` form, e.g. `x86_64-linux`.
    pub systems: Vec<String>,
    /// Minimum Nexa version able to install the package.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_nexa: Option<Version>,
}

/// `[repository]` — publication intent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositorySection {
    /// Intended channel.
    pub channel: Channel,
}

/// How a dependency relates to the package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DependencyKind {
    /// Needed at runtime.
    Runtime,
    /// Needed to build.
    Build,
    /// Optional enhancement.
    Optional,
    /// Must never be installed alongside this package.
    Conflict,
}

impl std::fmt::Display for DependencyKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Runtime => "runtime",
            Self::Build => "build",
            Self::Optional => "optional",
            Self::Conflict => "conflict",
        })
    }
}

/// A dependency or conflict edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dependency {
    /// Target package id.
    pub id: PackageId,
    /// SemVer requirement, e.g. `>=1.2, <2`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Relationship.
    pub kind: DependencyKind,
    /// Why the edge exists (shown in `nexa tree`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Kind of upstream source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKind {
    /// A git repository.
    Git,
    /// A release tarball.
    Tarball,
    /// A vendored source archive shipped with the manifest, addressed by digest.
    Archive,
}

/// A reproducible upstream source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// Source kind.
    pub kind: SourceKind,
    /// Absolute https URL (or `git+ssh`, rejected at publish time for public repos).
    pub url: String,
    /// Pinned revision for git sources.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
    /// SRI hash, e.g. `sha256-<base64>` or `sha256:<hex>`.
    pub hash: String,
}

/// `[build]` — how to produce the package. Deliberately separate from `[package]`.
///
/// Nexa does not ship shell build scripts: the build is a fully pinned Nix evaluation, so
/// the recipe is data, not code. A `path:` flake is allowed for local iteration but is
/// refused by `nexa-publish`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    /// Backend name; must be `nix` for schema 1.
    #[serde(default = "default_backend")]
    pub backend: String,
    /// Pinned flake reference supplying the attribute.
    pub flake: FlakeRef,
    /// Attribute path inside the flake.
    pub attribute: String,
    /// Upstream sources consumed by the build (informational + auditable).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Source>,
    /// Whether the package needs an unfree licence exception at build time.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unfree: bool,
    /// Build inputs captured at publish time (`nix flake metadata --json`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub locked_inputs: std::collections::BTreeMap<String, String>,
}

fn default_backend() -> String {
    "nix".to_string()
}

/// `[metadata]` — community and catalogue information.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Metadata {
    /// Maintainer contact (person or team).
    pub maintainer: String,
    /// Catalogue categories.
    #[serde(default)]
    pub categories: Vec<Category>,
    /// Search keywords.
    #[serde(default)]
    pub keywords: Vec<String>,
    /// SPDX or URL identifying the package definition's own licence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub definition_license: Option<String>,
}

/// A whole `package.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Manifest schema version.
    pub schema: SchemaVersion,
    /// Program metadata.
    pub package: Package,
    /// Supported systems.
    pub compatibility: Compatibility,
    /// Publication intent.
    pub repository: RepositorySection,
    /// Dependencies and conflicts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<Dependency>,
    /// Build instructions.
    pub build: Build,
    /// Catalogue metadata.
    pub metadata: Metadata,
}

impl Manifest {
    /// Parse from TOML text, checking the schema version before anything else.
    ///
    /// # Errors
    /// - [`ManifestError::Schema`] for an unsupported schema.
    /// - [`ManifestError::Syntax`] for invalid TOML.
    /// - [`ManifestError::Structure`] for shape mismatches.
    pub fn from_toml_str(text: &str) -> Result<Self, ManifestError> {
        #[derive(Deserialize)]
        struct Header {
            schema: Option<u32>,
        }
        let header: Header = toml::from_str(text)?;
        let version = header.schema.ok_or_else(|| {
            ManifestError::Structure(
                "missing required field `schema` (expected `schema = 1` at the top of the file)"
                    .into(),
            )
        })?;
        SchemaVersion(version).check()?;
        toml::from_str(text).map_err(|err| ManifestError::Structure(err.to_string()))
    }

    /// Read and parse a manifest file.
    ///
    /// # Errors
    /// Adds [`ManifestError::Io`] to the errors of [`Manifest::from_toml_str`].
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ManifestError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| ManifestError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_toml_str(&text)
    }

    /// Validate the manifest's invariants.
    ///
    /// # Errors
    /// Returns [`ManifestError::Invalid`] carrying every diagnostic when at least one is an
    /// error. Warnings are returned inside [`ValidationOutcome`].
    pub fn validate(&self) -> Result<ValidationOutcome, ManifestError> {
        validate(self)
    }

    /// Parse and validate in one step.
    ///
    /// # Errors
    /// Combines the errors of [`Manifest::from_toml_str`] and [`Manifest::validate`].
    pub fn load_validated(
        path: impl AsRef<Path>,
    ) -> Result<(Self, ValidationOutcome), ManifestError> {
        let manifest = Self::load(path)?;
        let outcome = manifest.validate()?;
        Ok((manifest, outcome))
    }

    /// Serialise back to canonical TOML.
    ///
    /// # Errors
    /// Returns [`ManifestError::Structure`] if serialisation fails (should not happen for a
    /// value obtained from this crate).
    pub fn to_toml_string(&self) -> Result<String, ManifestError> {
        toml::to_string_pretty(self).map_err(|err| ManifestError::Structure(err.to_string()))
    }

    /// Candidate build attributes, primary first.
    #[must_use]
    pub fn build_attributes(&self) -> Vec<&str> {
        vec![self.build.attribute.as_str()]
    }
}

/// Which kind of thing a variant points at.
///
/// The variant is the unit of cross-distribution support: one package, several ways of getting
/// it. A `native` variant is *not* a Nexa package translated into another format — it is an
/// explicit statement that this backend, on this distribution, has a package with this name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKindV2 {
    /// Built and published by Nexa (the schema-1 `[build]` path).
    Nexa,
    /// A pinned Nix flake attribute.
    Nix,
    /// A package the distribution itself provides, named in that manager's vocabulary.
    Native,
    /// A Flatpak application.
    Flatpak,
    /// A Snap package.
    Snap,
    /// An AppImage artifact.
    Appimage,
}

impl SourceKindV2 {
    /// Machine name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nexa => "nexa",
            Self::Nix => "nix",
            Self::Native => "native",
            Self::Flatpak => "flatpak",
            Self::Snap => "snap",
            Self::Appimage => "appimage",
        }
    }

    /// The backend that realises this kind of variant.
    #[must_use]
    pub fn backend(self) -> &'static str {
        match self {
            Self::Nexa | Self::Nix => "nix",
            Self::Native => "native",
            Self::Flatpak => "flatpak",
            Self::Snap => "snap",
            Self::Appimage => "appimage",
        }
    }

    /// Whether the variant refers to something a *distribution* package manager can install.
    #[must_use]
    pub fn is_distribution(self) -> bool {
        self == Self::Native
    }
}

impl std::fmt::Display for SourceKindV2 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Constraints a variant imposes on the machine.
///
/// Empty means "no constraint". Every field is checked in `nexa-backend`'s selector in this
/// order: system, distribution, version, libc, backend.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VariantConstraints {
    /// `arch-os` strings, as in `compatibility.systems`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub systems: Vec<String>,
    /// Distributions this variant is for, by `os-release` id (`debian`, `ubuntu`, `fedora`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub distributions: Vec<String>,
    /// Minimum distribution version (compared as the manager reports it, not semantically).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_distro_version: Option<String>,
    /// libc families: `glibc`, `musl`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub libc: Vec<String>,
    /// Backends that can realise this variant: `apt`, `dnf`, `pacman`, `zypper`, `apk`, `xbps`,
    /// `portage`, `nix`, `flatpak`, `snap`, `appimage`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backends: Vec<String>,
}

impl VariantConstraints {
    /// Whether nothing is constrained.
    #[must_use]
    pub fn is_unconstrained(&self) -> bool {
        self.systems.is_empty()
            && self.distributions.is_empty()
            && self.min_distro_version.is_none()
            && self.libc.is_empty()
            && self.backends.is_empty()
    }
}

/// Where a variant's package comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VariantSource {
    /// Kind of source.
    pub kind: SourceKindV2,
    /// The identifier *in the source's own vocabulary*:
    ///
    /// - `native`: the package name the distribution uses (`firefox-esr`, `firefox`)
    /// - `nix`: the flake reference, with `attribute` naming the attribute
    /// - `flatpak`: the application id (`org.mozilla.firefox`)
    /// - `snap`: the snap name
    /// - `appimage`: the artifact's canonical URL
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Package name in the backend's vocabulary, for `native`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    /// Backend that owns `package`, for `native`. Required whenever `package` is set, because a
    /// name means nothing without the manager that resolves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    /// Flake reference, for `nix`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flake: Option<String>,
    /// Attribute inside `flake`, for `nix`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribute: Option<String>,
    /// Where a `flatpak` application comes from (`flathub`), which is never assumed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// Artifact URL for `appimage`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// SRI digest of the artifact, mandatory for `appimage`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

/// One way of providing a package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    /// Stable name for this variant, unique within the manifest (`debian-12`, `any-nix`).
    pub name: String,
    /// Preference when several variants fit: higher wins.
    #[serde(default)]
    pub priority: i32,
    /// What this variant needs from the machine.
    #[serde(default)]
    pub requires: VariantConstraints,
    /// Where the package comes from.
    pub source: VariantSource,
}

/// A whole `package.toml` at schema 2.
///
/// Schema 1 remains valid and is read through [`Manifest`]. This type is the superset: it carries
/// every schema-1 field plus `[[variants]]`, and [`Manifest::variants`] answers the same question
/// for both (`[build]` becomes one implicit `nexa` variant). Reading a schema-1 file into this
/// type is how the two are kept from drifting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestV2 {
    /// Manifest schema version (1 or 2).
    pub schema: SchemaVersion,
    /// Program metadata.
    pub package: Package,
    /// Supported systems for the package as a whole.
    pub compatibility: Compatibility,
    /// Publication intent.
    pub repository: RepositorySection,
    /// Cross-platform variants; empty for a schema-1 manifest.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<Variant>,
    /// Dependencies and conflicts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<Dependency>,
    /// Build instructions for the `nexa` variant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<Build>,
    /// Catalogue metadata.
    pub metadata: Metadata,
}

impl Manifest {
    /// The package's variants, whichever schema it was written in.
    ///
    /// A schema-1 manifest has exactly one implicit variant: its `[build]`, which is what schema 1
    /// could express. A schema-2 manifest lists them explicitly. Callers never need to branch on
    /// the schema, which is what keeps a repository of schema-1 packages working.
    #[must_use]
    pub fn variants(&self) -> Vec<Variant> {
        vec![Variant {
            name: "nexa".to_string(),
            priority: 0,
            requires: VariantConstraints {
                systems: self.compatibility.systems.clone(),
                ..VariantConstraints::default()
            },
            source: VariantSource {
                kind: SourceKindV2::Nexa,
                id: None,
                package: None,
                backend: Some("nix".to_string()),
                flake: Some(self.build.flake.to_string()),
                attribute: Some(self.build.attribute.clone()),
                remote: None,
                url: None,
                hash: None,
            },
        }]
    }

    /// Read the same document as a schema-2 manifest, whatever its declared schema.
    ///
    /// # Errors
    /// [`ManifestError::Schema`] for an unsupported version, and the TOML errors of
    /// [`Manifest::from_toml_str`].
    pub fn read_v2(text: &str) -> Result<ManifestV2, ManifestError> {
        #[derive(Deserialize)]
        struct Header {
            schema: Option<u32>,
        }
        let header: Header = toml::from_str(text)?;
        let version = header.schema.ok_or_else(|| {
            ManifestError::Structure(
                "missing required field `schema` (expected `schema = 1` at the top of the file)"
                    .into(),
            )
        })?;
        SchemaVersion(version).check()?;
        let manifest: ManifestV2 =
            toml::from_str(text).map_err(|err| ManifestError::Structure(err.to_string()))?;
        // A schema-1 document read as v2 must still carry its build recipe, so the implicit
        // variant can be produced and nothing silently loses the way it is built.
        if manifest.schema.0 < crate::schema::VARIANTS_SCHEMA && manifest.build.is_none() {
            return Err(ManifestError::Structure(
                "a schema-1 manifest must have a `[build]` section".into(),
            ));
        }
        if manifest.variants.is_empty() && manifest.build.is_none() {
            return Err(ManifestError::Structure(
                "a schema-2 manifest needs at least one `[[variants]]` entry (or a `[build]`)"
                    .into(),
            ));
        }
        Ok(manifest)
    }

    /// Convert to the schema-2 representation, keeping `[build]` as the `nexa` variant.
    ///
    /// Used by the migration tooling and by validation, so both schemas are checked by the same
    /// rules.
    #[must_use]
    pub fn to_v2(&self) -> ManifestV2 {
        ManifestV2 {
            schema: SchemaVersion(crate::schema::VARIANTS_SCHEMA),
            package: self.package.clone(),
            compatibility: self.compatibility.clone(),
            repository: self.repository.clone(),
            variants: self.variants(),
            dependencies: self.dependencies.clone(),
            build: Some(self.build.clone()),
            metadata: self.metadata.clone(),
        }
    }
}

impl ManifestV2 {
    /// The variants, with `[build]` folded in when no explicit `nexa` variant was written.
    ///
    /// A schema-2 author may keep `[[variants]]` for the other backends and leave `[build]` as the
    /// way the `nexa` variant is produced. That is the migration path that needs no edit.
    #[must_use]
    pub fn all_variants(&self) -> Vec<Variant> {
        let mut variants = self.variants.clone();
        if let Some(build) = &self.build
            && !variants.iter().any(|v| v.source.kind == SourceKindV2::Nexa)
        {
            variants.insert(
                0,
                Variant {
                    name: "nexa".to_string(),
                    priority: 0,
                    requires: VariantConstraints {
                        systems: self.compatibility.systems.clone(),
                        ..VariantConstraints::default()
                    },
                    source: VariantSource {
                        kind: SourceKindV2::Nexa,
                        id: None,
                        package: None,
                        backend: Some("nix".to_string()),
                        flake: Some(build.flake.to_string()),
                        attribute: Some(build.attribute.clone()),
                        remote: None,
                        url: None,
                        hash: None,
                    },
                },
            );
        }
        variants
    }

    /// Package metadata as the schema-1 type, for code that has not yet moved.
    #[must_use]
    pub fn package(&self) -> &Package {
        &self.package
    }
}
