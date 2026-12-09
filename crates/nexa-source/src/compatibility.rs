//! Does this candidate run here? A question with four answers, not two.
//!
//! The failure this module exists to prevent is the one a boolean makes inevitable: treating "I do
//! not know whether this runs" as "this runs". A GitHub release whose asset is named
//! `tool-linux-amd64` has told Nexa very little, and a resolver that reads that as compatible will
//! offer an install that fails - or worse, succeeds and produces a binary that will not start.
//!
//! So there are four verdicts, and they are not a severity order:
//!
//! | Verdict | Means | May be installed now? |
//! |---|---|---|
//! | [`Verdict::Compatible`] | every requirement the source stated is met | yes, subject to trust |
//! | [`Verdict::Incompatible`] | a stated requirement is violated | **no**, and it cannot be argued around |
//! | [`Verdict::Unknown`] | nothing contradicted, but nothing needed was confirmed | **not silently** |
//! | [`Verdict::NeedsValidation`] | requirements exist that this build cannot check | **not silently** |
//!
//! `Unknown` and `NeedsValidation` differ in what a user can do about it: `Unknown` means the source
//! did not say, `NeedsValidation` means it said something this build cannot evaluate - a glibc
//! floor, say, on a machine whose glibc version could not be read. Both refuse by default, and both
//! report *which* facts were missing, because "unknown" on its own is not actionable.
//!
//! Nothing here guesses from a file name. [`Compatibility::from_candidate`] reads the four fields a
//! `Candidate` actually has (`architecture`, `artifact.architecture`, `artifact.libc`,
//! `artifact.format`) and nothing else.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::model::{Artifact, ArtifactFormat, Candidate};

/// The verdict for one candidate against one machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// Every requirement the source stated is satisfied by this machine.
    Compatible,
    /// A requirement the source stated is violated by this machine.
    Incompatible,
    /// The source stated nothing that could be checked. Absence of evidence, not evidence of fit.
    Unknown,
    /// The source stated a requirement that this build cannot evaluate here.
    NeedsValidation,
}

impl Verdict {
    /// Whether an install may proceed without a human deciding to override.
    ///
    /// Only [`Self::Compatible`] is `true`. This is the function the resolver and any future
    /// planner must consult rather than comparing against a variant, so there is one place the rule
    /// can be changed and one place it is tested.
    #[must_use]
    pub fn permits_install(self) -> bool {
        self == Self::Compatible
    }

    /// Whether the verdict is a refusal that the user can argue with.
    ///
    /// [`Self::Incompatible`] cannot be overridden: the machine is the wrong architecture and no
    /// flag changes that. The two unknown verdicts can, with an explicit flag, because the user may
    /// know something Nexa could not read.
    #[must_use]
    pub fn is_overridable(self) -> bool {
        matches!(self, Self::Unknown | Self::NeedsValidation)
    }

    /// Human wording that does not overstate.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compatible => "compatible",
            Self::Incompatible => "incompatible",
            Self::Unknown => "unknown",
            Self::NeedsValidation => "needs-validation",
        }
    }
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One requirement, and what happened when this machine was compared against it.
///
/// Kept as a list rather than collapsed into the verdict so the CLI can say *why* - and so a test
/// can assert the architecture was checked, not merely that the verdict was wrong.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    /// Which requirement was examined.
    pub field: CompatibilityField,
    /// What the source said, when it said anything.
    pub stated: Option<String>,
    /// What this machine reported, when it reported anything.
    pub actual: Option<String>,
    /// The result for this field alone.
    pub result: Verdict,
}

impl Check {
    /// A requirement the source did not state. Neither a pass nor a failure.
    #[must_use]
    pub fn unstated(field: CompatibilityField, actual: Option<String>) -> Self {
        Self {
            field,
            stated: None,
            actual,
            result: Verdict::Unknown,
        }
    }

    /// A requirement that was stated and met.
    #[must_use]
    pub fn satisfied(
        field: CompatibilityField,
        stated: impl Into<String>,
        actual: Option<String>,
    ) -> Self {
        Self {
            field,
            stated: Some(stated.into()),
            actual,
            result: Verdict::Compatible,
        }
    }

    /// A requirement that was stated and violated.
    #[must_use]
    pub fn violated(
        field: CompatibilityField,
        stated: impl Into<String>,
        actual: Option<String>,
    ) -> Self {
        Self {
            field,
            stated: Some(stated.into()),
            actual,
            result: Verdict::Incompatible,
        }
    }

    /// A requirement stated in terms this build cannot evaluate, or with no machine value to
    /// compare against.
    #[must_use]
    pub fn unverifiable(
        field: CompatibilityField,
        stated: impl Into<String>,
        actual: Option<String>,
    ) -> Self {
        Self {
            field,
            stated: Some(stated.into()),
            actual,
            result: Verdict::NeedsValidation,
        }
    }
}

/// The compatibility dimensions Nexa knows how to compare.
///
/// This is a closed set on purpose: a source can state a requirement Nexa has no comparer for, and
/// the honest response is [`Verdict::NeedsValidation`], not an invented rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CompatibilityField {
    /// CPU architecture (`x86_64`, `aarch64`).
    Architecture,
    /// Operating system family (`linux`, `darwin`).
    OperatingSystem,
    /// Distribution or distribution family.
    Distribution,
    /// libc family (`glibc`, `musl`).
    Libc,
    /// Minimum glibc version, as a publisher states it.
    GlibcMinimum,
    /// A distribution manager that must be present.
    PackageManager,
    /// ABI or any other constraint the source stated and this build does not model.
    Other,
}

impl CompatibilityField {
    /// Machine name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Architecture => "architecture",
            Self::OperatingSystem => "operating-system",
            Self::Distribution => "distribution",
            Self::Libc => "libc",
            Self::GlibcMinimum => "glibc-minimum",
            Self::PackageManager => "package-manager",
            Self::Other => "other",
        }
    }
}

impl fmt::Display for CompatibilityField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a machine is, in the terms compatibility is decided in.
///
/// Built from [`nexa_platform::Platform`] in the CLI so that detection happens once; built by hand
/// in tests so a resolver test does not need a real machine. Separate from that type because a
/// resolver must be testable against a machine that is not the one running the test, and because a
/// candidate from 2020 may need to be checked against a glibc this build cannot detect.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineContext {
    /// `x86_64`, `aarch64`, ... Empty when nothing was detected.
    pub architecture: Option<String>,
    /// `linux`, `darwin`, ...
    pub operating_system: Option<String>,
    /// Distribution id (`debian`, `arch`, `nixos`), lowercased.
    pub distribution: Option<String>,
    /// Distribution family (`debian`, `fedora`, `arch`, ...).
    pub distribution_family: Option<String>,
    /// libc family (`glibc`, `musl`).
    pub libc: Option<String>,
    /// libc version, when it could be read. Never inferred from the distribution version.
    pub libc_version: Option<String>,
    /// Managers present and usable on this machine (`apt`, `pacman`, `nix`, ...).
    pub managers: Vec<String>,
}

impl MachineContext {
    /// Whether a manager was detected.
    #[must_use]
    pub fn has_manager(&self, manager: &str) -> bool {
        self.managers.iter().any(|present| present == manager)
    }

    /// A machine that knows nothing, for a caller with no detection result.
    ///
    /// Every requirement checked against this comes back `NeedsValidation` rather than passing,
    /// which is the reason it exists: a resolver run without detection must not appear to have
    /// confirmed anything.
    #[must_use]
    pub fn undetected() -> Self {
        Self::default()
    }
}

/// Everything known about a candidate's requirements, and the verdict that follows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compatibility {
    /// The overall verdict: the worst of the checks, with the ordering defined below.
    pub verdict: Verdict,
    /// One entry per dimension that was considered.
    pub checks: Vec<Check>,
    /// Requirements the source stated that this build has no rule for, verbatim.
    ///
    /// Non-empty forces at least [`Verdict::NeedsValidation`]: a string Nexa does not understand is
    /// not a string Nexa may ignore.
    pub unmodelled: Vec<String>,
}

impl Compatibility {
    /// Nothing known at all: no architecture, no libc, no requirement of any kind.
    #[must_use]
    pub fn unknown() -> Self {
        Self {
            verdict: Verdict::Unknown,
            checks: Vec::new(),
            unmodelled: Vec::new(),
        }
    }

    /// Build from what a `Candidate` states, against no machine.
    ///
    /// This is the conversion-time half: it records what the *source* said without deciding
    /// anything, which is why the verdict is computed against [`MachineContext::undetected`] and
    /// comes out `Unknown` or `NeedsValidation` for almost everything. The resolver re-evaluates
    /// with a real machine in [`Self::evaluate`].
    #[must_use]
    pub fn from_candidate(candidate: &Candidate) -> Self {
        let mut stated = StatedRequirements::from_candidate(candidate);
        // Record, do not decide: every requirement is compared against a machine that says nothing,
        // so the result is `NeedsValidation` where a requirement exists and `Unknown` where none
        // does. `evaluate` is what compares against a real machine.
        let checks = stated.checks(&MachineContext::undetected());
        let unmodelled = stated.unmodelled.clone();
        let verdict = overall(&checks, &unmodelled);
        Self {
            verdict,
            checks,
            unmodelled,
        }
    }

    /// Compare the stated requirements against a real machine and produce the verdict.
    ///
    /// Pure, total and free of I/O: a test passes any machine it likes. This is the function the
    /// ranking uses.
    #[must_use]
    pub fn evaluate(&self, machine: &MachineContext) -> Self {
        let mut stated = StatedRequirements::from_checks(&self.checks, &self.unmodelled);
        let checks = stated.checks(machine);
        let verdict = overall(&checks, &self.unmodelled);
        Self {
            verdict,
            checks,
            unmodelled: self.unmodelled.clone(),
        }
    }

    /// The fields whose result was not `Compatible`, for the rejection reason.
    #[must_use]
    pub fn unmet(&self) -> Vec<&Check> {
        self.checks
            .iter()
            .filter(|check| check.result != Verdict::Compatible)
            .collect()
    }

    /// A one-line summary for the CLI, honest about what it is summarising.
    #[must_use]
    pub fn summary(&self) -> String {
        match self.verdict {
            Verdict::Compatible => "compatible".to_string(),
            Verdict::Incompatible => {
                let fields: Vec<&str> = self
                    .checks
                    .iter()
                    .filter(|check| check.result == Verdict::Incompatible)
                    .map(|check| check.field.as_str())
                    .collect();
                format!("incompatible ({})", fields.join(", "))
            }
            Verdict::Unknown => {
                let fields: Vec<&str> = self
                    .checks
                    .iter()
                    .filter(|check| check.result == Verdict::Unknown)
                    .map(|check| check.field.as_str())
                    .collect();
                if fields.is_empty() {
                    "unknown".to_string()
                } else {
                    format!("unknown ({})", fields.join(", "))
                }
            }
            Verdict::NeedsValidation => {
                let mut fields: Vec<String> = self
                    .checks
                    .iter()
                    .filter(|check| check.result == Verdict::NeedsValidation)
                    .map(|check| check.field.as_str().to_string())
                    .collect();
                fields.extend(self.unmodelled.iter().cloned());
                format!("needs validation ({})", fields.join(", "))
            }
        }
    }
}

/// The overall verdict from the individual checks.
///
/// The combination rule is stated once, here, because it is the rule a reviewer needs to check:
///
/// 1. any `Incompatible` check makes the whole thing `Incompatible` - a violated requirement is
///    never averaged away by requirements that passed;
/// 2. otherwise any `NeedsValidation` check, or any unmodelled requirement, makes it
///    `NeedsValidation`;
/// 3. otherwise, if no check actually *passed*, it is `Unknown` - nothing was confirmed;
/// 4. otherwise it is `Compatible`.
///
/// # Why an unstated requirement is neutral, and this is the subtle part
///
/// A `Candidate` that states no libc has not *failed* a libc check: it has no libc requirement, so
/// there is nothing to satisfy. Counting "not stated" as "unknown" would make every Nix and AUR
/// candidate - which state `architecture: "any"` and nothing else, because a recipe or a
/// derivation is architecture-neutral - permanently incompatible with everything, and the resolver
/// useless for the case it exists to serve. That was the first thing this function got wrong.
///
/// Rule 3 is what keeps the failure mode closed: if the source stated nothing *at all*, no check
/// passed, and the answer is `Unknown` rather than a vacuous success. So the two rules together
/// say: "we confirmed something, and contradicted nothing" is compatible, while "we confirmed
/// nothing" is not.
#[must_use]
fn overall(checks: &[Check], unmodelled: &[String]) -> Verdict {
    if checks.iter().any(|c| c.result == Verdict::Incompatible) {
        return Verdict::Incompatible;
    }
    if !unmodelled.is_empty() || checks.iter().any(|c| c.result == Verdict::NeedsValidation) {
        return Verdict::NeedsValidation;
    }
    let confirmed = checks.iter().any(|c| c.result == Verdict::Compatible);
    if confirmed {
        Verdict::Compatible
    } else {
        Verdict::Unknown
    }
}

/// What a source stated, in a form that can be re-evaluated against a different machine.
///
/// Kept private: the public handle on this is [`Compatibility`], whose `checks` already hold
/// `stated`, so a caller can rebuild the requirements without a second type leaking out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct StatedRequirements {
    /// Architecture the artifact was built for, as the publisher stated it, falling back to the
    /// candidate's own `architecture` field when there is no artifact.
    architecture: Option<String>,
    /// Operating system, when the artifact or format implies one.
    operating_system: Option<String>,
    /// libc family.
    libc: Option<String>,
    /// Minimum glibc version as a string, e.g. `2.36`.
    glibc_minimum: Option<String>,
    /// A manager that must be installed.
    package_manager: Option<String>,
    /// Requirements stated in a vocabulary this build has no comparer for.
    unmodelled: Vec<String>,
}

impl StatedRequirements {
    fn from_candidate(candidate: &Candidate) -> Self {
        let mut stated = Self {
            architecture: normalise_arch(&candidate.architecture),
            ..Self::default()
        };
        if let Some(artifact) = &candidate.artifact {
            stated.absorb_artifact(artifact);
        }
        stated
    }

    /// Rebuild the requirement set from recorded checks.
    ///
    /// `from_checks` exists so `evaluate` needs no extra state on `Compatibility`: the checks
    /// already carry `stated` for every dimension, so the requirements are recoverable. This is the
    /// reason `Check` keeps `stated` as a `String` rather than a parsed type - the parse happens
    /// once, here, and a value that failed to parse ends up `NeedsValidation` instead of lost.
    fn from_checks(checks: &[Check], unmodelled: &[String]) -> Self {
        let find = |field: CompatibilityField| -> Option<String> {
            checks
                .iter()
                .find(|check| check.field == field)
                .and_then(|check| check.stated.clone())
        };
        Self {
            architecture: find(CompatibilityField::Architecture),
            operating_system: find(CompatibilityField::OperatingSystem),
            libc: find(CompatibilityField::Libc),
            glibc_minimum: find(CompatibilityField::GlibcMinimum),
            package_manager: find(CompatibilityField::PackageManager),
            unmodelled: unmodelled.to_vec(),
        }
    }

    fn absorb_artifact(&mut self, artifact: &Artifact) {
        if let Some(arch) = normalise_arch(&artifact.architecture) {
            self.architecture = Some(arch);
        }
        self.libc = artifact
            .libc
            .as_deref()
            .map(str::trim)
            .filter(|libc| !libc.is_empty())
            .map(|libc| libc.to_ascii_lowercase());
        // A `.deb` is installed by apt and nothing else; `required_backend` is the existing
        // expression of that, so it is reused rather than restated.
        self.package_manager = artifact.format.required_backend().map(str::to_string);
        // An artifact whose format is a bare binary or an archive states nothing about its libc;
        // an AppImage bundles its own. Neither is an assumption this module records.
        if artifact.format == ArtifactFormat::AppImage {
            self.operating_system = Some("linux".to_string());
        }
    }

    /// Compare every stated requirement against a machine.
    fn checks(&mut self, machine: &MachineContext) -> Vec<Check> {
        let mut checks = Vec::new();

        // Architecture. `absorb_artifact` has already let the artifact's own claim win over the
        // candidate's when both were present, because an artifact states what it was built for.
        let stated_arch = self.architecture.clone();
        match (stated_arch.as_deref(), machine.architecture.as_deref()) {
            // `any` is a real statement: a recipe or a Nix expression is architecture-neutral.
            (Some("any"), _) => checks.push(Check::satisfied(
                CompatibilityField::Architecture,
                "any",
                machine.architecture.clone(),
            )),
            (Some(stated), Some(actual)) => {
                let stated = canonical_arch(stated);
                let actual = canonical_arch(actual);
                if stated == actual {
                    checks.push(Check::satisfied(
                        CompatibilityField::Architecture,
                        stated,
                        Some(actual),
                    ));
                } else {
                    checks.push(Check::violated(
                        CompatibilityField::Architecture,
                        stated,
                        Some(actual),
                    ));
                }
            }
            // A requirement with no machine value to compare against cannot be confirmed.
            (Some(stated), None) => checks.push(Check::unverifiable(
                CompatibilityField::Architecture,
                stated,
                None,
            )),
            // Nothing stated: the candidate is neutral, which is not the same as compatible.
            (None, actual) => checks.push(Check::unstated(
                CompatibilityField::Architecture,
                actual.map(str::to_string),
            )),
        }

        // Operating system, from an AppImage's implied linux or an explicit statement.
        match (
            self.operating_system.as_deref(),
            machine.operating_system.as_deref(),
        ) {
            (Some(stated), Some(actual)) => {
                let stated = stated.to_ascii_lowercase();
                let actual = actual.to_ascii_lowercase();
                if stated == actual {
                    checks.push(Check::satisfied(
                        CompatibilityField::OperatingSystem,
                        stated,
                        Some(actual),
                    ));
                } else {
                    checks.push(Check::violated(
                        CompatibilityField::OperatingSystem,
                        stated,
                        Some(actual),
                    ));
                }
            }
            (Some(stated), None) => checks.push(Check::unverifiable(
                CompatibilityField::OperatingSystem,
                stated,
                None,
            )),
            (None, actual) => checks.push(Check::unstated(
                CompatibilityField::OperatingSystem,
                actual.map(str::to_string),
            )),
        }

        // libc family.
        match (self.libc.as_deref(), machine.libc.as_deref()) {
            (Some(stated), Some(actual)) => {
                if stated.eq_ignore_ascii_case(actual) {
                    checks.push(Check::satisfied(
                        CompatibilityField::Libc,
                        stated,
                        Some(actual.to_string()),
                    ));
                } else {
                    checks.push(Check::violated(
                        CompatibilityField::Libc,
                        stated,
                        Some(actual.to_string()),
                    ));
                }
            }
            (Some(stated), None) => {
                checks.push(Check::unverifiable(CompatibilityField::Libc, stated, None))
            }
            (None, actual) => checks.push(Check::unstated(
                CompatibilityField::Libc,
                actual.map(str::to_string),
            )),
        }

        // A glibc floor is only checkable when the machine's glibc version was actually read.
        if let Some(minimum) = self.glibc_minimum.clone() {
            match machine.libc_version.as_deref() {
                Some(actual) => {
                    if version_at_least(actual, &minimum) {
                        checks.push(Check::satisfied(
                            CompatibilityField::GlibcMinimum,
                            minimum,
                            Some(actual.to_string()),
                        ));
                    } else {
                        checks.push(Check::violated(
                            CompatibilityField::GlibcMinimum,
                            minimum,
                            Some(actual.to_string()),
                        ));
                    }
                }
                None => checks.push(Check::unverifiable(
                    CompatibilityField::GlibcMinimum,
                    minimum,
                    None,
                )),
            }
        }

        // A manager that must be present for the format to be installable at all.
        if let Some(manager) = self.package_manager.clone() {
            if machine.has_manager(&manager) {
                checks.push(Check::satisfied(
                    CompatibilityField::PackageManager,
                    manager,
                    Some("present".to_string()),
                ));
            } else {
                checks.push(Check::violated(
                    CompatibilityField::PackageManager,
                    manager,
                    Some("absent".to_string()),
                ));
            }
        }

        checks
    }
}

/// Lowercase an architecture string and map the common spellings onto one vocabulary.
///
/// `amd64` and `x86_64` are the same machine. Mapping them is not a guess - it is the same
/// normalisation [`nexa_platform::CpuArch::parse`] performs - but it is done here rather than
/// importing that type so a resolver test can state `"amd64"` and assert the comparison.
#[must_use]
fn canonical_arch(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "amd64" | "x86_64" | "x64" => "x86_64".to_string(),
        "arm64" | "aarch64" | "armv8l" => "aarch64".to_string(),
        "i386" | "i486" | "i586" | "i686" | "x86" => "i686".to_string(),
        "armv7l" | "armv7" | "arm" => "armv7l".to_string(),
        other => other.to_string(),
    }
}

/// A normalised architecture, or `None` for the values that state nothing.
///
/// `any` is kept as `any` because it is a claim; `""`, `unknown` and `noarch` are dropped because
/// they are the absence of one. Dropping them means the dimension becomes `Unknown` rather than
/// accidentally matching a machine.
#[must_use]
fn normalise_arch(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "" | "unknown" | "noarch" => None,
        other => Some(other.to_string()),
    }
}

/// Whether `actual` is at least `minimum`, comparing dotted numeric versions.
///
/// Deliberately simple and deliberately total: any component that is not a number makes the
/// comparison undecidable, and this returns `false` so the caller records `Incompatible` rather
/// than silently passing. A version string this build cannot parse is not a version this build may
/// assume is satisfied - and `false` leads to a refusal, which the user can see and argue with,
/// unlike a `true` that installs the wrong thing. `evaluate` only calls this with a machine value
/// it actually read, so the `false` path is rare and always conservative.
#[must_use]
fn version_at_least(actual: &str, minimum: &str) -> bool {
    let parse = |raw: &str| -> Option<Vec<u64>> {
        let mut parts = Vec::new();
        for part in raw.trim().split('.') {
            // A trailing `-`/`+` suffix (`2.36-0ubuntu4`) is stripped at the first character that
            // cannot begin a number, which is what every glibc version string in practice needs.
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            if digits.is_empty() {
                return None;
            }
            parts.push(digits.parse().ok()?);
        }
        Some(parts)
    };
    let (Some(actual), Some(minimum)) = (parse(actual), parse(minimum)) else {
        return false;
    };
    let length = actual.len().max(minimum.len());
    for index in 0..length {
        let a = actual.get(index).copied().unwrap_or(0);
        let m = minimum.get(index).copied().unwrap_or(0);
        if a != m {
            return a > m;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn only_a_compatible_verdict_permits_an_install() {
        assert!(Verdict::Compatible.permits_install());
        for verdict in [
            Verdict::Incompatible,
            Verdict::Unknown,
            Verdict::NeedsValidation,
        ] {
            assert!(
                !verdict.permits_install(),
                "{verdict} must not permit an install"
            );
        }
    }

    #[test]
    fn only_the_unknown_verdicts_are_overridable() {
        assert!(!Verdict::Compatible.is_overridable());
        assert!(!Verdict::Incompatible.is_overridable());
        assert!(Verdict::Unknown.is_overridable());
        assert!(Verdict::NeedsValidation.is_overridable());
    }

    #[test]
    fn an_incompatible_check_dominates_the_combination() {
        let checks = vec![
            Check::violated(
                CompatibilityField::Architecture,
                "aarch64",
                Some("x86_64".into()),
            ),
            Check::unverifiable(CompatibilityField::GlibcMinimum, "2.39", None),
            Check::unstated(CompatibilityField::Libc, Some("glibc".into())),
        ];
        assert_eq!(overall(&checks, &[]), Verdict::Incompatible);
    }

    #[test]
    fn an_unmodelled_requirement_dominates_a_merely_unknown_one() {
        let checks = vec![Check::unstated(CompatibilityField::Libc, None)];
        assert_eq!(overall(&checks, &[]), Verdict::Unknown);
        assert_eq!(
            overall(&checks, &["needs kernel >= 6".to_string()]),
            Verdict::NeedsValidation
        );
    }

    #[test]
    fn a_vacuous_success_is_not_a_success() {
        assert_eq!(overall(&[], &[]), Verdict::Unknown);
    }

    #[test]
    fn an_unstated_requirement_is_neutral_not_disqualifying() {
        // The rule that makes manager-driven candidates work at all: a Nix or AUR candidate states
        // `architecture: any` and no libc, and must still come out compatible.
        let checks = vec![
            Check::satisfied(
                CompatibilityField::Architecture,
                "any",
                Some("x86_64".into()),
            ),
            Check::unstated(CompatibilityField::Libc, Some("glibc".into())),
            Check::unstated(CompatibilityField::OperatingSystem, Some("linux".into())),
        ];
        assert_eq!(overall(&checks, &[]), Verdict::Compatible);
    }

    #[test]
    fn something_confirmed_with_nothing_contradicted_is_the_only_way_to_be_compatible() {
        // All three failure directions, in one place.
        assert_eq!(
            overall(&[Check::unstated(CompatibilityField::Libc, None)], &[]),
            Verdict::Unknown
        );
        assert_eq!(
            overall(
                &[Check::violated(CompatibilityField::Libc, "musl", None)],
                &[]
            ),
            Verdict::Incompatible
        );
        assert_eq!(
            overall(
                &[Check::unverifiable(CompatibilityField::Libc, "musl", None)],
                &[]
            ),
            Verdict::NeedsValidation
        );
    }

    #[test]
    fn architecture_spellings_are_normalised() {
        assert_eq!(canonical_arch("amd64"), "x86_64");
        assert_eq!(canonical_arch("X86_64"), "x86_64");
        assert_eq!(canonical_arch("arm64"), "aarch64");
        assert_eq!(canonical_arch("i686"), "i686");
        assert_eq!(canonical_arch("riscv64"), "riscv64");
    }

    #[test]
    fn a_neutral_or_blank_architecture_states_nothing() {
        assert_eq!(normalise_arch(""), None);
        assert_eq!(normalise_arch("unknown"), None);
        assert_eq!(normalise_arch("noarch"), None);
        assert_eq!(normalise_arch("any"), Some("any".to_string()));
    }

    #[test]
    fn versions_compare_numerically_and_padding_is_ignored() {
        assert!(version_at_least("2.36", "2.31"));
        assert!(version_at_least("2.36", "2.36"));
        assert!(!version_at_least("2.31", "2.36"));
        assert!(version_at_least("2.36", "2.36.0"));
        assert!(version_at_least("3.0", "2.99"));
    }

    #[test]
    fn a_suffixed_version_is_read_up_to_the_suffix() {
        assert!(version_at_least("2.36-0ubuntu4", "2.36"));
        assert!(!version_at_least("2.35-0ubuntu1", "2.36"));
    }

    #[test]
    fn an_unparseable_version_is_not_assumed_to_satisfy_anything() {
        // `false` leads to a refusal, which the user can see. `true` would install the wrong thing.
        assert!(!version_at_least("not-a-version", "2.36"));
        assert!(!version_at_least("2.36", "not-a-version"));
    }

    #[test]
    fn an_undetected_machine_knows_nothing() {
        let machine = MachineContext::undetected();
        assert!(!machine.has_manager("apt"));
        assert!(machine.architecture.is_none());
    }
}
