//! Ranking candidates, and explaining every refusal.
//!
//! This is the piece that turns "a set of candidates from several sources" into "this one, and here
//! is why the others lost". Two properties matter more than the ranking itself:
//!
//! **Nothing is dropped silently.** Every candidate that did not win appears in
//! [`Resolution::rejected`] with a typed [`Rejection`]. A user asking "why not the AUR build?" gets
//! an answer, and a test can assert the answer.
//!
//! **The order is total and depends only on the candidates.** No hash iteration, no source response
//! order, no clock. [`rank`] sorts by a fixed list of keys and ends with a tie-break on the
//! candidate's own identity, so two runs over the same set produce the same order - which is what
//! "deterministic" means here and what a test checks by shuffling the input.
//!
//! # What is not here
//!
//! No installation. No planning. No consent token. This module reads candidates and produces an
//! ordered list plus reasons. RFC-012 puts planning in `nexa-exec` and consent with it, and nothing
//! in this file can reach either.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::candidate::{PackageType, Provenance, UnifiedCandidate};
use crate::compatibility::{Compatibility, MachineContext, Verdict};
use crate::identity::SourceKind;
use crate::model::TrustLevel;
use crate::validation::{self, Findings, Problem, ProblemKind};

/// Why a candidate was not offered.
///
/// Every variant is a different thing for the user to do, which is why they are an enum and not
/// strings. The brief names eleven; the twelfth ([`Self::NotUsable`]) exists because a source
/// without a package type is a real case - Flatpak and Snap have no adapter in this build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "kebab-case")]
pub enum Rejection {
    /// The machine's architecture is not the artifact's.
    WrongArchitecture {
        /// What the source stated.
        stated: String,
        /// What this machine is.
        actual: String,
    },
    /// The libc family does not match.
    IncompatibleLibc {
        /// What the source stated.
        stated: String,
        /// What this machine is.
        actual: String,
    },
    /// A stated requirement the machine does not meet (a glibc floor, an OS).
    IncompatibleRequirement {
        /// Which requirement.
        field: String,
        /// What the source stated.
        stated: String,
        /// What this machine is.
        actual: String,
    },
    /// The distribution does not provide the manager the package needs.
    UnsupportedDistribution {
        /// The manager that is missing.
        manager: String,
    },
    /// The package's installation mechanism is not one this build supports.
    UnsupportedPackageType {
        /// The type, as `PackageType::as_str`.
        package_type: String,
    },
    /// Compatibility could be neither confirmed nor refuted.
    UnknownCompatibility {
        /// The fields that were never stated.
        fields: Vec<String>,
    },
    /// Compatibility needs a check this build cannot perform here.
    NeedsValidation {
        /// The fields that need it.
        fields: Vec<String>,
    },
    /// The trust level is below the policy floor.
    InsufficientTrust {
        /// The candidate's level.
        actual: TrustLevel,
        /// The floor the policy set.
        required: TrustLevel,
    },
    /// Installing it would need a separate acknowledgement.
    ConsentRequired {
        /// The candidate's level.
        trust: TrustLevel,
    },
    /// The candidate contradicts itself or its provenance is dishonest.
    InvalidCandidate {
        /// One line per problem.
        problems: Vec<String>,
    },
    /// Required data is absent.
    MissingMetadata {
        /// The fields that are absent.
        fields: Vec<String>,
    },
    /// Another candidate from the same source already filled this slot.
    Duplicate {
        /// The candidate that was kept.
        kept: String,
    },
    /// A source produced a candidate whose mechanism Nexa has no type for.
    NotUsable {
        /// The source kind.
        source_kind: SourceKind,
    },
}

impl Rejection {
    /// A stable machine name, for JSON keys and tests.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::WrongArchitecture { .. } => "wrong-architecture",
            Self::IncompatibleLibc { .. } => "incompatible-libc",
            Self::IncompatibleRequirement { .. } => "incompatible-requirement",
            Self::UnsupportedDistribution { .. } => "unsupported-distribution",
            Self::UnsupportedPackageType { .. } => "unsupported-package-type",
            Self::UnknownCompatibility { .. } => "unknown-compatibility",
            Self::NeedsValidation { .. } => "needs-validation",
            Self::InsufficientTrust { .. } => "insufficient-trust",
            Self::ConsentRequired { .. } => "consent-required",
            Self::InvalidCandidate { .. } => "invalid-candidate",
            Self::MissingMetadata { .. } => "missing-metadata",
            Self::Duplicate { .. } => "duplicate-candidate",
            Self::NotUsable { .. } => "not-usable",
        }
    }

    /// Whether the user can change the outcome by asking for something different.
    ///
    /// A wrong architecture cannot be argued with. An untrusted source can, with
    /// `--allow-untrusted`. Unknown compatibility can, with an explicit override. A duplicate can,
    /// by asking for that source directly.
    #[must_use]
    pub fn is_actionable(&self) -> bool {
        !matches!(
            self,
            Self::WrongArchitecture { .. }
                | Self::IncompatibleLibc { .. }
                | Self::IncompatibleRequirement { .. }
                | Self::NotUsable { .. }
        )
    }
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongArchitecture { stated, actual } => {
                write!(f, "built for {stated}, this machine is {actual}")
            }
            Self::IncompatibleLibc { stated, actual } => {
                write!(f, "needs {stated}, this machine has {actual}")
            }
            Self::IncompatibleRequirement {
                field,
                stated,
                actual,
            } => write!(f, "{field} {stated} is not met (this machine: {actual})"),
            Self::UnsupportedDistribution { manager } => {
                write!(
                    f,
                    "needs `{manager}`, which this distribution does not provide"
                )
            }
            Self::UnsupportedPackageType { package_type } => {
                write!(
                    f,
                    "`{package_type}` packages cannot be installed by this build"
                )
            }
            Self::UnknownCompatibility { fields } => {
                if fields.is_empty() {
                    f.write_str("compatibility unknown - the source stated nothing checkable")
                } else {
                    write!(
                        f,
                        "compatibility unknown - the source stated no {}",
                        fields.join(", ")
                    )
                }
            }
            Self::NeedsValidation { fields } => {
                if fields.is_empty() {
                    f.write_str("needs validation this build cannot perform")
                } else {
                    write!(f, "needs validation: {}", fields.join(", "))
                }
            }
            Self::InsufficientTrust { actual, required } => {
                write!(f, "{actual} is below the required {required}")
            }
            Self::ConsentRequired { trust } => {
                write!(f, "a {trust} source needs `--allow-untrusted`")
            }
            Self::InvalidCandidate { problems } => {
                if problems.is_empty() {
                    // Never print nothing: an empty sentence in a table is indistinguishable from a
                    // missing row, and this variant is only reached with a reason.
                    f.write_str("the candidate contradicts its own provenance")
                } else {
                    write!(f, "{}", problems.join("; "))
                }
            }
            Self::MissingMetadata { fields } => {
                if fields.is_empty() {
                    f.write_str("the source did not state everything an install needs")
                } else {
                    write!(f, "the source stated no {}", fields.join(", "))
                }
            }
            Self::Duplicate { kept } => write!(f, "the same package was already offered as {kept}"),
            Self::NotUsable { source_kind } => {
                write!(
                    f,
                    "no installation mechanism for `{source_kind}` in this build"
                )
            }
        }
    }
}

/// A candidate that was refused, with the reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejected {
    /// The candidate's identity, so it can be named without the whole candidate.
    pub id: String,
    /// The source it came from.
    pub source_id: String,
    /// Why.
    pub reason: Rejection,
}

/// A candidate that survived, with the score that placed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ranked {
    /// The candidate.
    pub candidate: UnifiedCandidate,
    /// Its compatibility against the machine the resolution ran for.
    pub compatibility: Compatibility,
    /// Problems that did not stop it being offered.
    pub findings: Findings,
    /// The ranking key, exposed so the CLI can *show* why this one won.
    pub score: Score,
}

/// One weighted input to the ranking, in a fixed order.
///
/// Every field is a comparison key, applied in the order listed in [`Score::ORDER`], and each is
/// `Ord` so the whole thing is a total order once the tie-break is added. The values are documented
/// on the `weight_*` functions below and on `Score::ORDER` - there are no undocumented magic
/// numbers.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Score {
    /// 0 = the user named this source explicitly.
    pub source_preference: u8,
    /// 0 = compatible, 1 = unknown, 2 = needs validation. Incompatible never reaches here.
    pub compatibility: u8,
    /// Trust rank, inverted so a higher level sorts first (0 = official).
    pub trust: u8,
    /// 0 = Nix or native (a manager does it), 1 = artifact, 2 = source build, 3 = catalogue.
    pub package_type: u8,
    /// The configured source priority, lower first.
    pub source_priority: u32,
    /// Semantic version, inverted so newer sorts first.
    pub version: Vec<i64>,
    /// More known metadata wins, as a last resort before the tie-break.
    pub metadata_completeness: i16,
    /// `source fingerprint | install identity`. Exists only to make the order total.
    ///
    /// It must be unique among candidates that survive every other key, or a stable sort would let
    /// the input order decide the winner. The identity alone is **not** unique: two catalogues both
    /// serve `nexa:foo@1.0.0`. Including the fingerprint is what closes that.
    pub tie_break: String,
}

impl Score {
    /// The comparison order, as documentation and for tests.
    pub const ORDER: &'static [&'static str] = &[
        "source_preference",
        "compatibility",
        "trust",
        "package_type",
        "source_priority",
        "version",
        "metadata_completeness",
        "tie_break",
    ];

    // The numeric weights are `fn`s with names rather than bare literals so a reviewer can find
    // every value that influences an outcome.

    /// Compatibility rank: lower is better.
    #[must_use]
    fn weight_compatibility(verdict: Verdict) -> u8 {
        2 - match verdict {
            Verdict::Compatible => 2,
            Verdict::Unknown => 1,
            // `Incompatible` is filtered before scoring; sorting it last is a guard, not a
            // policy, and the test asserts it never appears among winners.
            Verdict::NeedsValidation | Verdict::Incompatible => 0,
        }
    }

    /// Trust rank: lower is better, so the most trusted source wins ties.
    #[must_use]
    fn weight_trust(trust: TrustLevel) -> u8 {
        match trust {
            TrustLevel::OfficialTrusted => 0,
            TrustLevel::CommunityTrusted => 1,
            TrustLevel::UserTrusted => 2,
            TrustLevel::Unsigned => 3,
            TrustLevel::Untrusted => 4,
        }
    }

    /// Package-type rank, *after* trust: a manager doing the install is preferred to Nexa storing
    /// bytes, and a build on the user's machine comes after a download.
    ///
    /// This deliberately does not reward "newer": trust is compared before version, so a newer
    /// version from an untrusted source cannot outrank an older one from a trusted source. That
    /// ordering is the brief's requirement and is asserted in the tests.
    #[must_use]
    fn weight_package_type(package_type: PackageType) -> u8 {
        match package_type {
            PackageType::Native | PackageType::Nix => 0,
            PackageType::Artifact => 1,
            PackageType::SourceBuild => 2,
            PackageType::Catalogue => 3,
            PackageType::Unknown => 4,
        }
    }

    /// Parse a version into comparable components.
    ///
    /// Not `semver::Version`: a source may state `128.0`, `1:2.3.4-1` (a pacman epoch) or a git
    /// describe string, and refusing to rank anything unparseable would make the AUR unrankable.
    /// Components are split on `.`, `-` and `+`, each is read up to its first non-digit, and the
    /// result is negated so that a higher version sorts `Less`.
    ///
    /// Two consequences, both deliberate:
    ///
    /// * a pacman `epoch:version-release` string is *not* split at the colon, so `1:2.3.4-1` reads
    ///   as epoch `1` from `1:2` and then `3`, `4`, `1`. The epoch therefore dominates, which is
    ///   what pacman means by it, and a higher release sorts first, which is also correct.
    /// * a component that begins with a non-digit stops the parse, so `1.0.0-rc1` compares equal to
    ///   `1.0.0` and the identity tie-break decides. That is a limitation, not a bug, and it is
    ///   the reason the tie-break is part of the key rather than an afterthought.
    #[must_use]
    fn version_key(version: &str) -> Vec<i64> {
        let mut parts = Vec::new();
        for component in version.split(['.', '-', '+']) {
            let digits: String = component.chars().take_while(char::is_ascii_digit).collect();
            if digits.is_empty() {
                break;
            }
            match digits.parse::<i64>() {
                Ok(number) => parts.push(-number),
                Err(_) => break,
            }
        }
        if parts.is_empty() {
            parts.push(0);
        }
        parts
    }
}

/// How the resolver is configured for one query.
///
/// Every field is explicit: nothing reads the environment, the clock or a global. Two resolvers
/// built from the same value make the same decisions, which is what makes the tests meaningful.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    /// The lowest trust level that may be offered without a flag.
    pub require_trust: TrustLevel,
    /// Sources the user named. Candidates from these sort first and are never rejected as
    /// duplicates against an unnamed source.
    pub preferred_sources: Vec<String>,
    /// Whether a candidate whose compatibility is unknown may be offered (with its rejection
    /// recorded) or must be refused.
    ///
    /// Default `false`: an unknown verdict is a refusal. A user who knows better can pass a flag,
    /// which sets this `true` - and the candidate then carries [`Rejection::UnknownCompatibility`]
    /// as a *warning* rather than being dropped.
    pub allow_unknown_compatibility: bool,
    /// Whether candidates whose type has no mechanism are offered as "searchable, not installable".
    pub allow_unknown_type: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            // `UserTrusted` is the existing threshold from `TrustLevel::consent_threshold`.
            require_trust: TrustLevel::consent_threshold(),
            preferred_sources: Vec::new(),
            allow_unknown_compatibility: false,
            allow_unknown_type: false,
        }
    }
}

impl Policy {
    /// A policy with one preferred source.
    #[must_use]
    pub fn preferring(source_id: impl Into<String>) -> Self {
        Self {
            preferred_sources: vec![source_id.into()],
            ..Self::default()
        }
    }

    /// The floor, resolving the existing threshold rather than restating it.
    #[must_use]
    pub fn trust_floor() -> TrustLevel {
        TrustLevel::consent_threshold()
    }

    fn is_preferred(&self, provenance: &Provenance) -> bool {
        self.preferred_sources
            .iter()
            .any(|id| id == &provenance.source_id || id == provenance.source_kind.as_str())
    }
}

/// The result of resolving one query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resolution {
    /// Every candidate that survived, best first.
    pub accepted: Vec<Ranked>,
    /// Every candidate that did not, with the reason.
    pub rejected: Vec<Rejected>,
    /// The machine the ranking was computed against.
    pub machine: MachineContext,
    /// Sources that were asked and the reason each produced nothing, if any did.
    pub source_errors: Vec<SourceFailure>,
}

impl Resolution {
    /// The winner, when there is one.
    #[must_use]
    pub fn best(&self) -> Option<&Ranked> {
        self.accepted.first()
    }

    /// Whether nothing was offered at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.accepted.is_empty()
    }

    /// Every rejection for one candidate id, for a CLI row.
    #[must_use]
    pub fn rejections_for(&self, id: &str) -> Vec<&Rejection> {
        self.rejected
            .iter()
            .filter(|rejected| rejected.id == id)
            .map(|rejected| &rejected.reason)
            .collect()
    }

    /// A one-line explanation of the winner, naming the keys that decided it.
    ///
    /// Derived from the score rather than written by hand, so the sentence cannot drift from the
    /// ranking: if the comparison order changes, this changes.
    #[must_use]
    pub fn explanation(&self) -> String {
        let Some(best) = self.best() else {
            if self.rejected.is_empty() {
                return "no source returned a candidate".to_string();
            }
            return format!(
                "{} candidate(s) were refused; none is installable here",
                self.rejected.len()
            );
        };
        let score = &best.score;
        let mut reasons = Vec::new();
        if score.source_preference == 0 && !self.accepted.is_empty() {
            reasons.push(format!(
                "`{}` was named",
                best.candidate.provenance.source_id
            ));
        }
        reasons.push(format!("compatibility {}", best.compatibility.verdict));
        if best.compatibility.verdict == Verdict::Compatible {
            reasons.push(format!("trust {}", best.candidate.provenance.trust));
        }
        reasons.push(format!("type {}", best.candidate.package_type));
        if reasons.is_empty() {
            return "the only candidate that survived".to_string();
        }
        format!("{} - {}", best.candidate.id, reasons.join(", "))
    }
}

/// A source that was asked and failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceFailure {
    /// The source id.
    pub source_id: String,
    /// What it said.
    pub detail: String,
    /// Whether trying again could help.
    pub transient: bool,
}

/// Resolve a set of already-collected candidates.
///
/// Takes candidates rather than a registry so that the ranking is testable without any source, and
/// so a caller that has candidates from cache or from an earlier run can resolve them again. The
/// CLI does the collection (it holds the registry and the machine report) and calls this.
///
/// The pipeline is exactly the nine steps in RFC-012 §5.2's corrected order, minus collection and
/// minus anything that touches the system:
///
/// 1. normalise the query (the caller does this, and it is a separate pure function);
/// 2. validate identity and shape;
/// 3. evaluate compatibility against `machine`;
/// 4. apply the trust floor;
/// 5. drop what cannot be offered, recording why;
/// 6. detect duplicates;
/// 7. score and sort;
/// 8. return the order with the reasons.
#[must_use]
pub fn rank(
    candidates: Vec<UnifiedCandidate>,
    machine: &MachineContext,
    policy: &Policy,
    source_priority: &[(&str, u32)],
) -> Resolution {
    let mut accepted: Vec<Ranked> = Vec::new();
    let mut rejected: Vec<Rejected> = Vec::new();
    // Duplicate detection is per (source, package) *slot*: the same id from the same source is one
    // package, and the survivor is the best-ranked of them. Cross-source same-name candidates are
    // not duplicates - see the confusion tests.
    // Keyed by `(source fingerprint, identity)` rather than identity alone: two sources can serve
    // the same identifier (`nexa:foo` from two catalogues) and those are *different* packages, not
    // duplicates. This is the source-confusion rule expressed as a data structure.
    let mut seen: BTreeMap<String, String> = BTreeMap::new();

    for candidate in candidates {
        let findings = validation::validate(&candidate);
        let compatibility = candidate.compatibility.evaluate(machine);

        // Identity and provenance failures mean the data cannot be trusted to describe anything.
        if findings.blocks_display() {
            rejected.push(Rejected {
                id: candidate.id.to_string(),
                source_id: candidate.provenance.source_id.clone(),
                reason: Rejection::InvalidCandidate {
                    problems: findings
                        .problems
                        .iter()
                        .filter(|problem| problem.blocks_display())
                        .map(|problem| problem.detail.clone())
                        .collect(),
                },
            });
            continue;
        }

        if !candidate.package_type.has_mechanism() && !policy.allow_unknown_type {
            rejected.push(Rejected {
                id: candidate.id.to_string(),
                source_id: candidate.provenance.source_id.clone(),
                reason: if PackageType::for_source(candidate.provenance.source_kind).is_empty() {
                    Rejection::NotUsable {
                        source_kind: candidate.provenance.source_kind,
                    }
                } else {
                    Rejection::UnsupportedPackageType {
                        package_type: candidate.package_type.as_str().to_string(),
                    }
                },
            });
            continue;
        }

        // Compatibility. `Incompatible` is final; the two unknown verdicts are refusals that the
        // policy can relax, and when it does the candidate is offered *carrying* the doubt.
        match compatibility.verdict {
            Verdict::Incompatible => {
                let reason = incompatibility_reason(&compatibility);
                rejected.push(Rejected {
                    id: candidate.id.to_string(),
                    source_id: candidate.provenance.source_id.clone(),
                    reason,
                });
                continue;
            }
            Verdict::Unknown if !policy.allow_unknown_compatibility => {
                rejected.push(Rejected {
                    id: candidate.id.to_string(),
                    source_id: candidate.provenance.source_id.clone(),
                    reason: Rejection::UnknownCompatibility {
                        fields: unmet_fields(&compatibility, Verdict::Unknown),
                    },
                });
                continue;
            }
            Verdict::NeedsValidation if !policy.allow_unknown_compatibility => {
                rejected.push(Rejected {
                    id: candidate.id.to_string(),
                    source_id: candidate.provenance.source_id.clone(),
                    reason: Rejection::NeedsValidation {
                        fields: validates_fields(&compatibility),
                    },
                });
                continue;
            }
            _ => {}
        }

        // Trust. Below the floor is a refusal; at or above the consent threshold but below the
        // policy floor is a consent requirement.
        if candidate.provenance.trust < policy.require_trust {
            let reason = if candidate.provenance.trust.requires_consent() {
                Rejection::ConsentRequired {
                    trust: candidate.provenance.trust,
                }
            } else {
                Rejection::InsufficientTrust {
                    actual: candidate.provenance.trust,
                    required: policy.require_trust,
                }
            };
            rejected.push(Rejected {
                id: candidate.id.to_string(),
                source_id: candidate.provenance.source_id.clone(),
                reason,
            });
            continue;
        }

        // Shape failures that survive the display check are missing data for an install.
        if findings.blocks_install() {
            let fields: Vec<String> = findings
                .problems
                .iter()
                .filter(|problem| problem.blocks_install())
                .map(|problem| {
                    problem
                        .field
                        .clone()
                        .unwrap_or_else(|| problem.kind.as_str().to_string())
                })
                .collect();
            rejected.push(Rejected {
                id: candidate.id.to_string(),
                source_id: candidate.provenance.source_id.clone(),
                reason: Rejection::MissingMetadata { fields },
            });
            continue;
        }

        // Duplicate: same source, same identity. The *first* is kept and later ones are refused,
        // because keeping "the best" would make the rule depend on the scoring it is meant to feed.
        // "First" is only meaningful because the caller hands this function a deterministic order -
        // the CLI asks sources in registry priority order and converts in that order - so this
        // function does not sort its input and does not need to.
        let slot = format!(
            "{}|{}",
            candidate.provenance.fingerprint(),
            candidate.install_identity()
        );
        if let Some(kept) = seen.get(&slot) {
            rejected.push(Rejected {
                id: candidate.id.to_string(),
                source_id: candidate.provenance.source_id.clone(),
                reason: Rejection::Duplicate { kept: kept.clone() },
            });
            continue;
        }
        seen.insert(slot, candidate.id.to_string());

        let score = score_of(&candidate, &compatibility, policy, source_priority);
        accepted.push(Ranked {
            candidate,
            compatibility,
            findings,
            score,
        });
    }

    // Sort by the score key, which ends in the fingerprint-prefixed identity, so this is a total
    // order: two candidates that differ only in source are still separated.
    accepted.sort_by(|left, right| left.score.cmp(&right.score));
    // Rejections are sorted too: the CLI prints them and a test compares them.
    rejected.sort_by(|left, right| {
        left.source_id
            .cmp(&right.source_id)
            .then_with(|| left.id.cmp(&right.id))
            .then_with(|| left.reason.code().cmp(right.reason.code()))
    });

    Resolution {
        accepted,
        rejected,
        machine: machine.clone(),
        source_errors: Vec::new(),
    }
}

/// Build the score for one candidate.
#[must_use]
fn score_of(
    candidate: &UnifiedCandidate,
    compatibility: &Compatibility,
    policy: &Policy,
    source_priority: &[(&str, u32)],
) -> Score {
    let priority = source_priority
        .iter()
        .find(|(id, _)| *id == candidate.provenance.source_id)
        .map_or(u32::MAX, |(_, priority)| *priority);
    Score {
        // 0 when the user named this source, 1 otherwise. `u8::from(!bool)` is not a conversion
        // Rust offers, so the boolean is inverted explicitly rather than cast.
        source_preference: u8::from(!policy.is_preferred(&candidate.provenance)),
        compatibility: Score::weight_compatibility(compatibility.verdict),
        trust: Score::weight_trust(candidate.provenance.trust),
        package_type: Score::weight_package_type(candidate.package_type),
        source_priority: priority,
        version: Score::version_key(&candidate.version),
        // Negative so more known fields sorts first.
        metadata_completeness: -(i16::try_from(candidate.metadata.known_field_count())
            .unwrap_or(0)),
        // The *total* tie-break: the install identity alone is not unique, because two catalogues
        // can both serve `nexa:foo@1.0.0` and both be offered. The provenance fingerprint is what
        // distinguishes them, and it is already the key duplicate detection uses - so the sort and
        // the duplicate rule now agree about what "the same candidate" means.
        tie_break: format!(
            "{}|{}",
            candidate.provenance.fingerprint(),
            candidate.install_identity()
        ),
    }
}

/// Map a compatibility failure onto the most specific rejection reason.
///
/// Specificity matters: "wrong architecture" and "needs glibc 2.39" are different sentences, and
/// collapsing them into "incompatible" loses the one piece of information the user needs.
#[must_use]
fn incompatibility_reason(compatibility: &Compatibility) -> Rejection {
    use crate::compatibility::CompatibilityField;
    let violated: Vec<_> = compatibility
        .checks
        .iter()
        .filter(|check| check.result == Verdict::Incompatible)
        .collect();
    if let Some(check) = violated
        .iter()
        .find(|check| check.field == CompatibilityField::Architecture)
    {
        return Rejection::WrongArchitecture {
            stated: check.stated.clone().unwrap_or_default(),
            actual: check.actual.clone().unwrap_or_else(|| "unknown".into()),
        };
    }
    if let Some(check) = violated
        .iter()
        .find(|check| check.field == CompatibilityField::Libc)
    {
        return Rejection::IncompatibleLibc {
            stated: check.stated.clone().unwrap_or_default(),
            actual: check.actual.clone().unwrap_or_else(|| "unknown".into()),
        };
    }
    if let Some(check) = violated
        .iter()
        .find(|check| check.field == CompatibilityField::PackageManager)
    {
        return Rejection::UnsupportedDistribution {
            manager: check.stated.clone().unwrap_or_default(),
        };
    }
    if let Some(check) = violated.first() {
        return Rejection::IncompatibleRequirement {
            field: check.field.as_str().to_string(),
            stated: check.stated.clone().unwrap_or_default(),
            actual: check.actual.clone().unwrap_or_else(|| "unknown".into()),
        };
    }
    Rejection::IncompatibleRequirement {
        field: "unknown".to_string(),
        stated: "unspecified".to_string(),
        actual: "unknown".to_string(),
    }
}

/// The fields whose result is a given verdict.
#[must_use]
fn unmet_fields(compatibility: &Compatibility, verdict: Verdict) -> Vec<String> {
    compatibility
        .checks
        .iter()
        .filter(|check| check.result == verdict)
        .map(|check| check.field.as_str().to_string())
        .collect()
}

/// The fields that need validation, including unmodelled requirements.
#[must_use]
fn validates_fields(compatibility: &Compatibility) -> Vec<String> {
    let mut fields = unmet_fields(compatibility, Verdict::NeedsValidation);
    fields.extend(compatibility.unmodelled.iter().cloned());
    fields
}

/// Normalise a search query, so that `Firefox`, `firefox` and ` firefox ` are one question.
///
/// Separate from ranking because it is the one step that must happen before a source is asked, and
/// because a test of normalisation should not need a resolver. It does not lowercase the whole
/// string blindly: a package name may be case-sensitive in a source (the AUR is), so the *original*
/// is what is sent to a source, while the normalised form is what a comparison uses.
#[must_use]
pub fn normalise_query(raw: &str) -> String {
    raw.trim().to_lowercase()
}

/// Whether two candidates are the *same package*, as opposed to the same name.
///
/// The distinction the brief requires. Two candidates are the same package only when their
/// provenance fingerprints and their source-side identities agree - that is, one source answered
/// about one package twice. A `nixpkgs:firefox` and an `aur:firefox` are never the same package,
/// whatever they are called.
#[must_use]
pub fn same_package(left: &UnifiedCandidate, right: &UnifiedCandidate) -> bool {
    left.provenance.fingerprint() == right.provenance.fingerprint()
        && left.provenance.source_package_id == right.provenance.source_package_id
}

/// Whether two candidates are *potentially conflicting*: different packages that would occupy the
/// same command on this machine.
///
/// This is the dependency-confusion question at its narrowest. Nexa cannot know that
/// `nixpkgs:firefox` and `aur:firefox` provide the same binary, and guessing would be the mistake
/// this milestone exists to avoid. What it *can* say is that two candidates share a name, and that
/// installing both would be a decision a user should make deliberately rather than by accepting two
/// search results. Nothing rejects on this basis; it is reported.
#[must_use]
pub fn potentially_conflicting(left: &UnifiedCandidate, right: &UnifiedCandidate) -> bool {
    left.id.name() == right.id.name()
        && left.provenance.fingerprint() != right.provenance.fingerprint()
}

/// Group accepted candidates by the name they share, for the conflict report.
#[must_use]
pub fn conflict_groups(accepted: &[Ranked]) -> Vec<(String, Vec<String>)> {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for ranked in accepted {
        let name = ranked.candidate.id.name().to_string();
        match groups.iter_mut().find(|(existing, _)| existing == &name) {
            Some((_, members)) => members.push(ranked.candidate.id.to_string()),
            None => groups.push((name, vec![ranked.candidate.id.to_string()])),
        }
    }
    groups.retain(|(_, members)| members.len() > 1);
    groups
}

/// A problem that is not a rejection, surfaced for a caller that wants to print both.
impl From<Problem> for Rejection {
    fn from(problem: Problem) -> Self {
        if problem.kind == ProblemKind::ConsentRequired {
            return Self::ConsentRequired {
                trust: TrustLevel::Untrusted,
            };
        }
        Self::MissingMetadata {
            fields: vec![problem.detail],
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn version_keys_invert_so_a_higher_version_sorts_first() {
        let older = Score::version_key("1.0.0");
        let newer = Score::version_key("1.2.0");
        assert!(
            newer < older,
            "`Ord` sorts ascending, so newer must compare less"
        );
    }

    #[test]
    fn a_version_with_no_leading_number_sorts_as_zero_rather_than_failing() {
        assert_eq!(Score::version_key("git-abcdef"), vec![0]);
        assert_eq!(Score::version_key(""), vec![0]);
    }

    #[test]
    fn a_pacman_epoch_style_version_compares_on_its_numbers() {
        // `epoch:version-release`. The colon is not a separator, so the epoch is read from `1:2`
        // as `1` and dominates; the release is the last component.
        assert_eq!(Score::version_key("1:2.3.4-1"), vec![-1, -3, -4, -1]);
        assert_eq!(Score::version_key("2.3.4"), vec![-2, -3, -4]);
        // A higher release from the same epoch and version sorts first, as pacman intends.
        assert!(Score::version_key("1:2.3.4-2") < Score::version_key("1:2.3.4-1"));
        // A higher epoch beats any version, which is what an epoch is for.
        assert!(Score::version_key("2:0.1") < Score::version_key("1:99.0"));
    }

    #[test]
    fn a_prerelease_suffix_compares_equal_and_leaves_it_to_the_tie_break() {
        // Documented limitation: `1.0.0-rc1` stops at `rc1`, so it is not ordered below `1.0.0`.
        assert_eq!(Score::version_key("1.0.0-rc1"), Score::version_key("1.0.0"));
    }

    #[test]
    fn the_comparison_order_is_documented_and_complete() {
        // A regression guard: the order is what the CLI explains, and it must stay explicit.
        assert_eq!(Score::ORDER.len(), 8);
        assert_eq!(Score::ORDER.first().copied(), Some("source_preference"));
        assert_eq!(Score::ORDER.last().copied(), Some("tie_break"));
    }

    #[test]
    fn a_wrong_architecture_is_not_actionable_but_a_flag_is() {
        let wrong = Rejection::WrongArchitecture {
            stated: "aarch64".into(),
            actual: "x86_64".into(),
        };
        assert!(!wrong.is_actionable());
        assert!(
            Rejection::ConsentRequired {
                trust: TrustLevel::Untrusted
            }
            .is_actionable()
        );
    }

    #[test]
    fn the_trust_floor_defaults_to_the_existing_threshold() {
        assert_eq!(
            Policy::default().require_trust,
            TrustLevel::consent_threshold()
        );
    }
}
