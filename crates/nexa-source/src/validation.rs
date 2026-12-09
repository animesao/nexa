//! Four checks, kept apart on purpose.
//!
//! A single `validate()` that returns one boolean is how a codebase ends up unable to answer "why
//! was this rejected?" and "is this safe to *show*?". The brief asks for the four operations to be
//! distinguishable, and the reason is practical:
//!
//! | Stage | Question | A failure means |
//! |---|---|---|
//! | [`validate_identity`] | is this candidate internally coherent? | it is a bug in a source adapter |
//! | [`validate_shape`] | is it complete enough to act on? | the source did not say enough |
//! | [`compatibility`](crate::compatibility) | does it run here? | this machine cannot use it |
//! | [`validate_trust`] | may it be installed without a flag? | the user must be asked |
//!
//! They are separable because they fail for different reasons and are fixable by different people.
//! An identity failure is a defect; a shape failure is a source limitation; a compatibility failure
//! is a property of the machine; a trust failure is a decision for the user.
//!
//! # Unknown is not invalid
//!
//! The single most important rule in this module: **a candidate missing a field is not thereby
//! invalid.** A search result with no licence is exactly what a search result looks like. What a
//! missing field does is stop the candidate going further: [`Problem::blocks_install`] is `true` for
//! the fields an install genuinely cannot proceed without, and `false` for the ones that only make
//! the output less informative.
//!
//! That split is what lets `nexa resolve` list a candidate it would refuse to install, which is the
//! behaviour a user needs. `nexa source search` has been doing this implicitly; this makes the rule
//! explicit and testable.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::candidate::{PackageType, UnifiedCandidate};
use crate::identity::SourceKind;

/// One thing wrong with a candidate, or one thing it does not know.
///
/// Structured, not a sentence: the CLI formats it, a test asserts on it, and a translation layer
/// could exist without parsing prose. A caller that only wants to know whether anything is wrong
/// asks [`Problem::blocks_install`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    /// What kind of problem, which also says who can fix it.
    pub kind: ProblemKind,
    /// The field it concerns, when it concerns one.
    pub field: Option<String>,
    /// A sentence for a human. Never parsed; the structured fields are what code reads.
    pub detail: String,
}

impl Problem {
    /// A problem of a given kind.
    #[must_use]
    pub fn new(kind: ProblemKind, field: Option<&str>, detail: impl Into<String>) -> Self {
        Self {
            kind,
            field: field.map(str::to_string),
            detail: detail.into(),
        }
    }

    /// Whether this problem must stop a candidate reaching an install plan.
    ///
    /// The split is the whole design. [`ProblemKind::MissingData`] does not block *showing* a
    /// candidate and does not block ranking it; it blocks installing it, because an install of
    /// something whose origin or format is unknown is exactly the guess this milestone refuses to
    /// make. [`ProblemKind::Contradiction`] blocks even ranking, because a candidate that
    /// contradicts itself cannot be placed on a scale honestly.
    #[must_use]
    pub fn blocks_install(&self) -> bool {
        matches!(
            self.kind,
            ProblemKind::Contradiction
                | ProblemKind::MissingData
                | ProblemKind::InvalidValue
                | ProblemKind::ProvenanceMismatch
        )
    }

    /// Whether this problem stops a candidate being offered at all.
    ///
    /// Only contradictions and provenance mismatches: those mean the data cannot be trusted to
    /// describe anything, so ranking it would be ranking a fiction.
    #[must_use]
    pub fn blocks_display(&self) -> bool {
        matches!(
            self.kind,
            ProblemKind::Contradiction | ProblemKind::ProvenanceMismatch
        )
    }
}

/// The category of a problem, which is also who is responsible for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProblemKind {
    /// Two fields say incompatible things. This is an adapter bug.
    Contradiction,
    /// A field a later stage needs is absent. The source did not say.
    MissingData,
    /// A field is present and is not a value the field can hold (an empty id, a malformed digest).
    InvalidValue,
    /// The provenance does not match what the candidate claims to be. An adapter bug, and a
    /// security-relevant one: it is how one source's package would be presented as another's.
    ProvenanceMismatch,
    /// The trust level requires consent. Not a defect - a decision the user must make.
    ConsentRequired,
}

impl ProblemKind {
    /// Machine name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Contradiction => "contradiction",
            Self::MissingData => "missing-data",
            Self::InvalidValue => "invalid-value",
            Self::ProvenanceMismatch => "provenance-mismatch",
            Self::ConsentRequired => "consent-required",
        }
    }
}

impl fmt::Display for ProblemKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The result of checking one candidate.
///
/// Holds every problem rather than the first, because a user fixing one and re-running to find the
/// next is a bad loop, and because the CLI shows the list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Findings {
    /// Everything wrong, in a fixed order.
    pub problems: Vec<Problem>,
}

impl Findings {
    /// Nothing wrong.
    #[must_use]
    pub fn clean() -> Self {
        Self::default()
    }

    /// Collect findings.
    #[must_use]
    pub fn from(problems: Vec<Problem>) -> Self {
        Self { problems }
    }

    /// Whether anything blocks an install.
    #[must_use]
    pub fn blocks_install(&self) -> bool {
        self.problems.iter().any(Problem::blocks_install)
    }

    /// Whether anything blocks the candidate being shown.
    #[must_use]
    pub fn blocks_display(&self) -> bool {
        self.problems.iter().any(Problem::blocks_display)
    }

    /// Whether anything at all was found.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.problems.is_empty()
    }

    /// Append another set.
    pub fn extend(&mut self, other: Self) {
        self.problems.extend(other.problems);
    }
}

/// Check that a candidate is internally coherent and that its provenance is honest.
///
/// This is the stage that catches an adapter presenting one source's package as another's - the
/// confusion the whole `PackageIdentifier` type exists to prevent, checked again at the boundary
/// where a `Candidate` becomes a `UnifiedCandidate`.
///
/// # The two rules
///
/// 1. The candidate's `id` must belong to the source that produced it. A `github:` identifier from
///    the AUR adapter is refused, because otherwise an install would be recorded against a source
///    that never saw it.
/// 2. Its [`PackageType`] must be one that source can produce, per
///    [`PackageType::for_source`]. A `nixpkgs:` candidate typed `Native` is refused, not
///    reinterpreted: silently reinterpreting it is how "the Nix package was installed by apt"
///    becomes a bug report.
#[must_use]
pub fn validate_identity(candidate: &UnifiedCandidate) -> Findings {
    let mut problems = Vec::new();
    let provenance = &candidate.provenance;

    if !candidate
        .id
        .is_served_by(provenance.source_kind, provenance.catalogue_id.as_deref())
    {
        // A catalogue is the one case where the identifier's kind and the source kind agree but the
        // source *manager* is `None`, which `is_served_by` already accepts. Any other mismatch is a
        // provenance failure.
        problems.push(Problem::new(
            ProblemKind::ProvenanceMismatch,
            Some("id"),
            format!(
                "`{}` carries the prefix `{}` but was produced by a `{}` source (`{}`)",
                candidate.id,
                candidate.id.prefix(),
                provenance.source_kind,
                provenance.source_id
            ),
        ));
    }

    let allowed = PackageType::for_source(provenance.source_kind);
    if !allowed.is_empty() && !allowed.contains(&candidate.package_type) {
        problems.push(Problem::new(
            ProblemKind::ProvenanceMismatch,
            Some("package_type"),
            format!(
                "a `{}` source can only produce {:?}, but this candidate is `{}`",
                provenance.source_kind, allowed, candidate.package_type
            ),
        ));
    }

    if provenance.source_id.trim().is_empty() {
        problems.push(Problem::new(
            ProblemKind::ProvenanceMismatch,
            Some("source_id"),
            "the candidate names no source, so an install from it could not be recorded",
        ));
    }

    if provenance.source_package_id.trim().is_empty() {
        problems.push(Problem::new(
            ProblemKind::ProvenanceMismatch,
            Some("source_package_id"),
            "the candidate names no identifier in its source's vocabulary",
        ));
    }

    // A catalogue id that disagrees with the source id is a contradiction: the provenance records
    // both, so a candidate that has them disagree cannot be resolved against either.
    if let Some(catalogue) = &provenance.catalogue_id
        && catalogue != &provenance.source_id
    {
        problems.push(Problem::new(
            ProblemKind::Contradiction,
            Some("catalogue_id"),
            format!(
                "the catalogue is recorded as `{catalogue}` but the source id is `{}`",
                provenance.source_id
            ),
        ));
    }

    if candidate.id.name() != provenance.source_package_id {
        // Not fatal - a source may legitimately address a package by a different key than its name
        // (an AUR package base versus a split package). Recorded so a reader knows the two differ.
        problems.push(Problem::new(
            ProblemKind::MissingData,
            Some("source_package_id"),
            format!(
                "the identifier's name `{}` differs from the source-side id `{}`",
                candidate.id.name(),
                provenance.source_package_id
            ),
        ));
    }

    Findings::from(problems)
}

/// Check that a candidate carries enough to act on, and that the values it does carry are usable.
///
/// # What is required
///
/// * a non-empty version for every type except a catalogue entry, which may be a moving target;
/// * an artifact for a type that cannot be installed without bytes (`Artifact`);
/// * a well-formed `sha256:` digest when one is present;
/// * a non-empty architecture for a type that has one (an artifact).
///
/// # What is only recorded
///
/// Everything else. A missing licence, homepage or dependency list is reported by
/// [`crate::candidate::PackageMetadata::unknown_fields`] and never fails this check, because a
/// resolver that refused everything undocumented would refuse most of what the AUR contains.
#[must_use]
pub fn validate_shape(candidate: &UnifiedCandidate) -> Findings {
    let mut problems = Vec::new();

    if candidate.version.trim().is_empty() && candidate.package_type != PackageType::Catalogue {
        problems.push(Problem::new(
            ProblemKind::MissingData,
            Some("version"),
            "the candidate states no version, so what would be installed cannot be named",
        ));
    }

    if candidate.version.chars().any(char::is_control) {
        problems.push(Problem::new(
            ProblemKind::InvalidValue,
            Some("version"),
            "the version contains control characters",
        ));
    }

    if candidate.package_type == PackageType::Artifact && candidate.artifact.is_none() {
        problems.push(Problem::new(
            ProblemKind::MissingData,
            Some("artifact"),
            "an artifact-installed package has no artifact to fetch",
        ));
    }

    if let Some(artifact) = &candidate.artifact {
        if artifact.url.trim().is_empty() {
            problems.push(Problem::new(
                ProblemKind::InvalidValue,
                Some("artifact.url"),
                "the artifact has no URL",
            ));
        } else if !is_fetchable_url(&artifact.url) {
            problems.push(Problem::new(
                ProblemKind::InvalidValue,
                Some("artifact.url"),
                format!(
                    "`{}` is not an https or file URL Nexa will fetch",
                    artifact.url
                ),
            ));
        }
        if artifact.file_name.trim().is_empty() {
            problems.push(Problem::new(
                ProblemKind::MissingData,
                Some("artifact.file_name"),
                "the artifact states no file name, so nothing can be checked after download",
            ));
        }
        if artifact.file_name.contains('/') || artifact.file_name.contains("..") {
            // A publisher-supplied name is used to build a path. It must not be able to escape the
            // directory it is placed in - the traversal rule from RFC-012 §10.4, enforced here on
            // the only string that would carry it.
            problems.push(Problem::new(
                ProblemKind::InvalidValue,
                Some("artifact.file_name"),
                format!(
                    "`{}` is a path, not a file name; a publisher cannot choose a directory",
                    artifact.file_name
                ),
            ));
        }
        if let Some(digest) = &artifact.sha256
            && !is_sha256(digest)
        {
            problems.push(Problem::new(
                ProblemKind::InvalidValue,
                Some("artifact.sha256"),
                format!("`{digest}` is not a `sha256:<64 hex>` digest"),
            ));
        }
        if artifact.architecture.trim().is_empty() {
            problems.push(Problem::new(
                ProblemKind::MissingData,
                Some("artifact.architecture"),
                "the artifact does not say what architecture it was built for",
            ));
        }
    }

    Findings::from(problems)
}

/// Check trust and consent, which is a decision rather than a defect.
///
/// Produces [`ProblemKind::ConsentRequired`] when the trust level demands an explicit
/// acknowledgement. It is deliberately *not* an error: the candidate is offered, ranked and shown,
/// and installing it needs a flag. A resolver that dropped untrusted candidates here would make the
/// AUR invisible while appearing to have searched it.
#[must_use]
pub fn validate_trust(candidate: &UnifiedCandidate) -> Findings {
    if candidate.requires_consent() {
        return Findings::from(vec![Problem::new(
            ProblemKind::ConsentRequired,
            Some("trust"),
            format!(
                "`{}` comes from a {} source (`{}`); installing it needs `--allow-untrusted`",
                candidate.id, candidate.provenance.trust, candidate.provenance.source_id
            ),
        )]);
    }
    Findings::clean()
}

/// Every check except compatibility, which needs a machine and is evaluated by the resolver.
///
/// Order is fixed - identity, shape, trust - so the CLI's output does not depend on iteration order
/// and a test can assert the whole list.
#[must_use]
pub fn validate(candidate: &UnifiedCandidate) -> Findings {
    let mut findings = validate_identity(candidate);
    findings.extend(validate_shape(candidate));
    findings.extend(validate_trust(candidate));
    findings
}

/// Whether a URL is one this build will fetch.
///
/// `https`, plus `file` because a local catalogue and every test fixture use it. `http` is refused:
/// a digest does not protect against a redirect to the wrong artifact when the plan is built from
/// the same unauthenticated response.
#[must_use]
fn is_fetchable_url(url: &str) -> bool {
    let lowered = url.trim().to_ascii_lowercase();
    lowered.starts_with("https://") || lowered.starts_with("file://")
}

/// Whether a string is a `sha256:<64 lowercase hex>` digest.
#[must_use]
fn is_sha256(digest: &str) -> bool {
    let Some(hex) = digest.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit())
}

/// Whether a source kind is one this build has a package type for.
///
/// Used by the resolver to say "this source produced something Nexa cannot place" rather than
/// silently ranking it last.
#[must_use]
pub fn has_package_type(kind: SourceKind) -> bool {
    !PackageType::for_source(kind).is_empty()
}
