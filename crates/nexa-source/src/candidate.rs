//! The unified package candidate: one package, from one source, with its unknowns intact.
//!
//! [`Candidate`](crate::model::Candidate) is what a source returns, and it is deliberately small:
//! nine fields every adapter can fill without lying. A resolver needs more than that - what kind of
//! thing the candidate is, what it needs to run, where it came from, and which fields nobody
//! supplied - and it needs all of it *without* the source gaining an opinion about policy.
//!
//! This module is that second shape. [`UnifiedCandidate`] wraps a source's `Candidate` and adds the
//! four things the existing type cannot express:
//!
//! ```text
//! nexa_source::Candidate          UnifiedCandidate
//! ─────────────────────           ─────────────────────────────────────────
//! id, version, summary           + package_type   what installing it involves
//! architecture: "any"            + compatibility  what it needs, field by field
//! trust: TrustLevel              + provenance     immutable: who said so, and how
//! artifact, source_id, channel   + metadata       every unknown recorded as unknown
//! ```
//!
//! # The rule that makes this worth having
//!
//! Every field added here is **optional, and `None` means unknown**. No field defaults to a value
//! that could be misread as assurance: a candidate with no `license` prints "unknown", never
//! "public domain", and a candidate with no `dependencies` is not a candidate with no dependencies.
//! [`PackageMetadata::unknown_fields`] exists so the CLI can say which ones nobody supplied instead
//! of leaving a blank that looks like "none".
//!
//! # Provenance is identity, not decoration
//!
//! [`Provenance`] is never merged, defaulted or inferred from a name. Conversion from a source's
//! `Candidate` copies the source kind, the source id, the trust level and the metadata origin
//! across unchanged, and [`validate`](crate::validation::validate) refuses a candidate whose package
//! type is one its source could not have produced - a `nixpkgs:` candidate claiming to be a native package
//! is a contradiction, not a preference.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::compatibility::Compatibility;
use crate::identity::{PackageIdentifier, SourceKind};
use crate::model::{Artifact, Candidate, TrustLevel};

/// What installing a candidate actually involves.
///
/// The distinction matters because it decides which code path runs, and because a source is not
/// allowed to pick one it cannot honour: a `nixpkgs:` package is never "a native package", which is
/// the confusion [D-011](../../../DECISIONS.md) and the cross-distribution work exist to prevent.
///
/// Every variant names a *mechanism*, not a vendor. `Native` does not mean "Debian's package"; it
/// means "a package manager on this machine that the platform layer detected".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PackageType {
    /// Nix builds it and puts it in the store. Never installed by a distribution manager.
    Nix,
    /// A distribution's own manager (apt, dnf, pacman, zypper, apk, xbps, portage) installs it.
    Native,
    /// A recipe is built on this machine and the result is installed locally.
    ///
    /// The AUR is the only source of these today. [D-048](../../../DECISIONS.md) fixes how they are
    /// treated: untrusted by construction, and never built as root.
    SourceBuild,
    /// Nexa downloads a file and stores it itself. No manager is involved.
    Artifact,
    /// Nexa's own package registry installs it: no download, no manager, no build.
    Catalogue,
    /// The source did not say, or said something this build has no mechanism for.
    ///
    /// This is a real answer and it is not a failure: a candidate of unknown type can be searched
    /// for and shown, and it cannot be installed, because nothing here knows how.
    Unknown,
}

impl PackageType {
    /// Every type.
    pub const ALL: &'static [Self] = &[
        Self::Nix,
        Self::Native,
        Self::SourceBuild,
        Self::Artifact,
        Self::Catalogue,
        Self::Unknown,
    ];

    /// Machine name, used in JSON and in the ranking explanation.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nix => "nix",
            Self::Native => "native",
            Self::SourceBuild => "source-build",
            Self::Artifact => "artifact",
            Self::Catalogue => "catalogue",
            Self::Unknown => "unknown",
        }
    }

    /// Whether this type is enough to know *how* an install would proceed.
    ///
    /// `Unknown` is the only `false`: the other four each name a mechanism. That this is `true` does
    /// not mean the install is permitted - compatibility, trust and consent all still decide that -
    /// only that the mechanism is known.
    #[must_use]
    pub fn has_mechanism(self) -> bool {
        !matches!(self, Self::Unknown)
    }

    /// The types a given source kind can honestly produce.
    ///
    /// This table is the guard against one source's package being presented as another's. It is
    /// consulted by [`validate`](crate::validation::validate), so a `nixpkgs:` candidate typed
    /// `Native` is rejected rather than ranked.
    ///
    /// `Flatpak` and `Snap` return an empty slice: no adapter produces them through this layer yet,
    /// and inventing a mechanism for them here would be exactly the "declared, not implemented"
    /// failure this milestone is meant to avoid.
    #[must_use]
    pub fn for_source(kind: SourceKind) -> &'static [Self] {
        match kind {
            SourceKind::Nixpkgs | SourceKind::Nix => &[Self::Nix],
            SourceKind::Native => &[Self::Native],
            SourceKind::Aur => &[Self::SourceBuild],
            SourceKind::Github | SourceKind::AppImage | SourceKind::Portable => &[Self::Artifact],
            // A catalogue entry describes something it does not install: it may carry an artifact
            // for Nexa to store, or point at a registry entry Nexa owns.
            SourceKind::Nexa => &[Self::Artifact, Self::Catalogue],
            SourceKind::Flatpak | SourceKind::Snap => &[],
        }
    }
}

impl fmt::Display for PackageType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How the metadata was obtained, which is a different question from how much it is trusted.
///
/// A GitHub release and a catalogue index can both describe the same artifact; they are not equally
/// authoritative, and the difference is recorded rather than smoothed away. This is what
/// [D-049](../../../DECISIONS.md) is about at the level of a single field: trust is derived from
/// evidence, so the evidence has to be named.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MetadataOrigin {
    /// Read from the source's own API (the AUR RPC, the GitHub REST API, `nix search --json`).
    SourceApi,
    /// Read from a signed or unsigned catalogue index (`repository.json` and its channel files).
    CatalogueIndex,
    /// Read from a recipe on disk that the user supplied (a PKGBUILD).
    LocalRecipe,
    /// The caller did not say where it came from. Carried, not invented.
    Unknown,
}

impl MetadataOrigin {
    /// Machine name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SourceApi => "source-api",
            Self::CatalogueIndex => "catalogue-index",
            Self::LocalRecipe => "local-recipe",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for MetadataOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where a candidate came from, frozen at conversion time.
///
/// This type is **not** a summary of the source's descriptor: it is a copy of the facts that
/// mattered at the moment the candidate was read. A later change to a source's configuration
/// cannot rewrite history, so an install plan that names this provenance still names the source
/// that answered.
///
/// Nothing here is `Option` unless the underlying fact can genuinely be absent. `source_id` and
/// `source_kind` are always known because the adapter that produced the candidate was constructed
/// with them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    /// Stable source id: `nixpkgs`, `aur`, `github`, `nexa-official`, `apt`.
    pub source_id: String,
    /// What kind of source it is.
    pub source_kind: SourceKind,
    /// The identifier **in the source's own vocabulary**, exactly as it was returned.
    ///
    /// For the AUR this is the package base, for GitHub `owner/repository`. It is kept verbatim
    /// because a round trip to the source must not have to re-derive it.
    pub source_package_id: String,
    /// The catalogue this came from, when the source is a catalogue.
    ///
    /// A catalogue has an id of its own (`nexa-official`), distinct from the `nexa:` prefix: two
    /// catalogues both serve `nexa:foo`, and which one answered is what this records.
    pub catalogue_id: Option<String>,
    /// How the metadata was obtained.
    pub metadata_origin: MetadataOrigin,
    /// Where the bytes would come from, when there are bytes.
    pub artifact_origin: Option<String>,
    /// The trust level the source declared for this candidate.
    ///
    /// Copied, never recomputed here: [D-049](../../../DECISIONS.md) derives trust from evidence in
    /// the adapter that holds the evidence, and a second derivation in this module would be a
    /// second chance to get it wrong.
    pub trust: TrustLevel,
}

impl Provenance {
    /// A stable string that identifies *where* this candidate came from, without the package name.
    ///
    /// Used to group candidates for duplicate detection: two candidates with the same fingerprint
    /// were produced by the same source, from the same catalogue, for the same source-side id - so
    /// a second one is a duplicate, not an alternative.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        let catalogue = self.catalogue_id.as_deref().unwrap_or("-");
        format!(
            "{}:{}/{catalogue}",
            self.source_kind.as_str(),
            self.source_id
        )
    }
}

/// Facts about a package that a source may or may not know.
///
/// **Every field is optional, and `None` means unknown.** Nothing here is defaulted to a value that
/// reads as assurance. The distinction the type is built to preserve:
///
/// * `license: None` - nobody said. Not "public domain", not "MIT".
/// * `dependencies: None` - nobody said. Not "no dependencies".
/// * `download_size: None` - nobody said. Not zero.
///
/// [`Self::unknown_fields`] makes that list printable, because a blank cell in a table is read as
/// "none" by everyone who did not write the code.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageMetadata {
    /// One-line description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Upstream project page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    /// SPDX identifier or a licence URL, as the source stated it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// Size in bytes after installation, when the source states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_size: Option<u64>,
    /// Size in bytes of the download, when the source states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_size: Option<u64>,
    /// Runtime dependencies, when the source states them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependencies: Option<Vec<String>>,
    /// `sha256:<hex>` for the artifact, copied from the artifact so the two cannot disagree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checksum: Option<String>,
    /// Signature information, when the publisher provides one.
    ///
    /// Absence is a state, not an error: [`TrustLevel`] already encodes what an unsigned candidate
    /// may be installed as, and a signature here never raises that level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<Signature>,
    /// Publication date as ISO 8601, when the source states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,
    /// Where the package's own page is, distinct from the artifact URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// Maintainer contact, as the source states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintainer: Option<String>,
    /// Other versions the source knows about, when it will list them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_versions: Option<Vec<String>>,
}

impl PackageMetadata {
    /// Every known field, as `(name, present)`, in one fixed order.
    ///
    /// A single table so that [`Self::unknown_fields`] and [`Self::known_field_count`] cannot
    /// disagree about how many fields there are. Fixed order because the list is printed and
    /// compared in tests: a `Vec` collected from a `HashMap` would depend on the hasher.
    #[must_use]
    fn fields(&self) -> [(&'static str, bool); 12] {
        [
            ("description", self.description.is_some()),
            ("homepage", self.homepage.is_some()),
            ("license", self.license.is_some()),
            ("package_size", self.package_size.is_some()),
            ("download_size", self.download_size.is_some()),
            ("dependencies", self.dependencies.is_some()),
            ("checksum", self.checksum.is_some()),
            ("signature", self.signature.is_some()),
            ("release_date", self.release_date.is_some()),
            ("source_url", self.source_url.is_some()),
            ("maintainer", self.maintainer.is_some()),
            ("available_versions", self.available_versions.is_some()),
        ]
    }

    /// How many fields this type has, all told.
    pub const FIELD_COUNT: usize = 12;

    /// The names of the fields this metadata does *not* know, in a fixed order.
    #[must_use]
    pub fn unknown_fields(&self) -> Vec<&'static str> {
        self.fields()
            .into_iter()
            .filter(|(_, present)| !present)
            .map(|(name, _)| name)
            .collect()
    }

    /// How many fields are known.
    ///
    /// Used as one ranking input (key 7 of 8), and it is deliberately *not* a measure of quality: a
    /// Nixpkgs candidate with three known fields is not worse than a GitHub candidate with eight,
    /// because they are not competing on the same axis. Being the penultimate key, it only decides
    /// between candidates that already tie on preference, compatibility, trust, package type,
    /// configured priority and version.
    #[must_use]
    pub fn known_field_count(&self) -> usize {
        self.fields()
            .into_iter()
            .filter(|(_, present)| *present)
            .count()
    }
}

/// A signature that the publisher supplied, as distinct from a signature Nexa verified.
///
/// The distinction is the whole point: this records *that* a signature was offered and whose it
/// claims to be. Whether it checks out is a question for the verification path, which does not
/// exist for source metadata yet. A candidate carrying one of these is not thereby trusted - see
/// [`Provenance::trust`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    /// Who the publisher says signed it, or the key id when one was given.
    pub signer: String,
    /// Algorithm as stated (`minisign`, `gpg`, `cosign`, `sigstore`).
    pub algorithm: String,
    /// Whether the signature was offered as a detached file or embedded.
    pub kind: SignatureKind,
}

/// How a signature was published.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignatureKind {
    /// A separate `.sig`/`.asc` beside the artifact.
    Detached,
    /// Appended to the artifact itself (a minisign block, a signed jar).
    Embedded,
    /// The source stated a signature exists without saying how.
    Unspecified,
}

/// One package, from one source, ready to be ranked and refused.
///
/// Built by [`Self::from_source`], never by hand in production code: the constructor is what
/// guarantees that provenance is copied rather than invented.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnifiedCandidate {
    /// `nixpkgs:firefox`, `aur:yay`, `github:owner/repository`, `apt:firefox`.
    pub id: PackageIdentifier,
    /// Version as the source stated it. Never normalised, because normalising is how `128.0` and
    /// `128.0.0` become "the same version" when they are two different strings from two sources.
    pub version: String,
    /// What installing it involves.
    pub package_type: PackageType,
    /// Where it came from, frozen.
    pub provenance: Provenance,
    /// What it needs in order to run, as stated. Never as guessed.
    pub compatibility: Compatibility,
    /// Everything the source knew, with the rest explicitly unknown.
    pub metadata: PackageMetadata,
    /// The bytes to fetch, when there are bytes.
    pub artifact: Option<Artifact>,
    /// Channel the source reported.
    pub channel: String,
    /// Anything a user should read before choosing it, carried from the source unchanged.
    pub warnings: Vec<String>,
}

impl UnifiedCandidate {
    /// Convert one source `Candidate` into the unified shape.
    ///
    /// This is the only conversion in the crate, and it is deliberately total: it never fails and
    /// never guesses. Whatever the source did not say becomes `None`, and whatever the source said
    /// is copied verbatim. Validation is a separate step
    /// ([`validate`](crate::validation::validate)) because "the source returned this" and "this is
    /// coherent" are different facts and the caller needs both.
    ///
    /// `origin` records how the caller obtained the metadata; it is not derivable from the
    /// candidate, and guessing it would defeat the point of recording it.
    #[must_use]
    pub fn from_source(candidate: &Candidate, kind: SourceKind, origin: MetadataOrigin) -> Self {
        let package_type = Self::infer_type(candidate, kind);
        let artifact = candidate.artifact.clone();
        let metadata = PackageMetadata {
            description: Some(candidate.summary.clone()).filter(|summary| !summary.is_empty()),
            checksum: artifact
                .as_ref()
                .and_then(|artifact| artifact.sha256.clone()),
            download_size: artifact.as_ref().and_then(|artifact| artifact.size),
            ..PackageMetadata::default()
        };
        let compatibility = Compatibility::from_candidate(candidate);
        let provenance = Provenance {
            source_id: candidate.source_id.clone(),
            source_kind: kind,
            source_package_id: candidate.id.name().to_string(),
            catalogue_id: if kind == SourceKind::Nexa {
                Some(candidate.source_id.clone())
            } else {
                None
            },
            metadata_origin: origin,
            artifact_origin: artifact.as_ref().map(|artifact| artifact.url.clone()),
            trust: candidate.trust,
        };
        Self {
            id: candidate.id.clone(),
            version: candidate.version.clone(),
            package_type,
            provenance,
            compatibility,
            metadata,
            artifact,
            channel: candidate.channel.clone(),
            warnings: candidate.warnings.clone(),
        }
    }

    /// What kind of package this is, from what the source returned.
    ///
    /// The rule is *narrow*: the source kind decides, except for a catalogue, which may describe
    /// either a downloadable artifact or an entry in Nexa's own registry. Nothing here looks at the
    /// package name, and nothing falls back to `Nix` - a candidate whose mechanism is unclear is
    /// `Unknown`, which is a refusal rather than a guess.
    #[must_use]
    pub fn infer_type(candidate: &Candidate, kind: SourceKind) -> PackageType {
        let _ = candidate;
        match kind {
            SourceKind::Nixpkgs | SourceKind::Nix => PackageType::Nix,
            SourceKind::Native => PackageType::Native,
            SourceKind::Aur => PackageType::SourceBuild,
            SourceKind::Github | SourceKind::AppImage | SourceKind::Portable => {
                PackageType::Artifact
            }
            SourceKind::Nexa => match &candidate.artifact {
                Some(_) => PackageType::Artifact,
                None => PackageType::Catalogue,
            },
            SourceKind::Flatpak | SourceKind::Snap => PackageType::Unknown,
        }
    }

    /// `nixpkgs:firefox@128.0`, the identity an install would be recorded under.
    ///
    /// Version is part of it on purpose: the ledger's question is "which bytes", and two versions
    /// from one source are two answers.
    #[must_use]
    pub fn install_identity(&self) -> String {
        format!("{}@{}", self.id, self.version)
    }

    /// Whether this candidate needs an explicit acknowledgement of its trust level.
    ///
    /// Delegates to [`TrustLevel::requires_consent`], which is the single definition of the rule.
    /// A source cannot turn this off and this method cannot disagree with it.
    #[must_use]
    pub fn requires_consent(&self) -> bool {
        self.provenance.trust.requires_consent()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::model::ArtifactFormat;

    fn source_candidate(id: &str, artifact: Option<Artifact>) -> Candidate {
        Candidate {
            id: id.parse().unwrap(),
            version: "1.0.0".into(),
            summary: "a thing".into(),
            architecture: "x86_64".into(),
            trust: TrustLevel::UserTrusted,
            artifact,
            source_id: "somewhere".into(),
            channel: "stable".into(),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn the_source_kind_decides_the_type_and_never_the_name() {
        // A package called `firefox` from the AUR is still a source build, whatever it is named.
        let candidate = source_candidate("aur:firefox", None);
        let unified =
            UnifiedCandidate::from_source(&candidate, SourceKind::Aur, MetadataOrigin::SourceApi);
        assert_eq!(unified.package_type, PackageType::SourceBuild);
    }

    #[test]
    fn an_empty_summary_is_absent_rather_than_an_empty_string() {
        let mut candidate = source_candidate("nixpkgs:thing", None);
        candidate.summary = String::new();
        let unified = UnifiedCandidate::from_source(
            &candidate,
            SourceKind::Nixpkgs,
            MetadataOrigin::SourceApi,
        );
        assert!(
            unified.metadata.description.is_none(),
            "an empty description is no description, and must not read as one"
        );
    }

    #[test]
    fn the_install_identity_includes_the_version() {
        let unified = UnifiedCandidate::from_source(
            &source_candidate("nixpkgs:firefox", None),
            SourceKind::Nixpkgs,
            MetadataOrigin::SourceApi,
        );
        assert_eq!(unified.install_identity(), "nixpkgs:firefox@1.0.0");
    }

    #[test]
    fn provenance_keeps_the_artifact_origin_when_there_is_one() {
        let artifact = Artifact {
            file_name: "x".into(),
            url: "https://example.org/x".into(),
            sha256: None,
            size: None,
            format: ArtifactFormat::Binary,
            architecture: "x86_64".into(),
            libc: None,
        };
        let unified = UnifiedCandidate::from_source(
            &source_candidate("github:o/r", Some(artifact)),
            SourceKind::Github,
            MetadataOrigin::SourceApi,
        );
        assert_eq!(
            unified.provenance.artifact_origin.as_deref(),
            Some("https://example.org/x")
        );
    }

    #[test]
    fn a_source_that_cannot_produce_a_type_lists_none() {
        // The table is the guard, so it is asserted directly: Flatpak and Snap have no adapter,
        // and an empty slice is how "nothing here can install this" is spelled.
        assert!(PackageType::for_source(SourceKind::Flatpak).is_empty());
        assert!(!PackageType::Unknown.has_mechanism());
        for known in [
            PackageType::Nix,
            PackageType::Native,
            PackageType::SourceBuild,
            PackageType::Artifact,
            PackageType::Catalogue,
        ] {
            assert!(known.has_mechanism(), "{known} names a mechanism");
        }
    }

    #[test]
    fn metadata_unknown_fields_are_in_a_fixed_order() {
        let empty = PackageMetadata::default();
        let first = empty.unknown_fields();
        let second = empty.unknown_fields();
        assert_eq!(first, second, "the order must not depend on hashing");
        assert_eq!(first.first().copied(), Some("description"));
        assert_eq!(first.last().copied(), Some("available_versions"));
    }
}
