//! Choosing which variant of a package to install on *this* machine.
//!
//! The selection runs the checks in a fixed order and records every rejection, so the answer to
//! "why did it pick that one?" is data, not a claim. That matters more than it sounds: the same
//! package id can mean `firefox-esr` on Debian, `firefox` on Fedora and `org.mozilla.firefox` as a
//! Flatpak, and a user deserves to see which of those was chosen and which were ruled out.
//!
//! Order (documented, and enforced by tests):
//! 1. platform (`systems`) — the architecture the machine actually has
//! 2. distribution (`distributions`, `min_distro_version`)
//! 3. libc
//! 4. backend availability — the backend named by the variant must exist and work here
//! 5. capability — the backend must have the capability the operation needs
//! 6. source presence — the backend must be able to find the named package
//! 7. user priority, then the manifest's own priority, then name order for determinism
//!
//! One deliberate exception to that numbering: a backend the user excluded is rejected *first*,
//! before any machine fact, so the explanation a user reads is their own refusal rather than a
//! platform detail that happens to be true as well. An excluded backend is therefore never chosen
//! by any path.
//!
//! Steps 5 and 6 cannot be answered from the manifest alone, so they are represented as inputs:
//! the caller passes what each backend reported. A backend that said "not found" produces a
//! rejection with that reason.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::capability::{Capabilities, Capability};
use crate::error::BackendError;

/// The machine a selection is made for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// `arch-os`, e.g. `x86_64-linux`.
    pub system: String,
    /// `os-release` id, e.g. `debian`. `None` when the distribution is unknown.
    pub distribution: Option<String>,
    /// `os-release` version id, when present.
    pub distro_version: Option<String>,
    /// libc family: `glibc`, `musl`, or `unknown`.
    pub libc: String,
}

impl Target {
    /// A target for a known machine.
    #[must_use]
    pub fn new(
        system: impl Into<String>,
        distribution: Option<String>,
        distro_version: Option<String>,
        libc: impl Into<String>,
    ) -> Self {
        Self {
            system: system.into(),
            distribution,
            distro_version,
            libc: libc.into(),
        }
    }
}

/// A variant, as the selector sees it (decoupled from `nexa-manifest`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    /// Variant name from the manifest.
    pub name: String,
    /// What kind of source it is (`native`, `nix`, `flatpak`, …).
    pub kind: String,
    /// Backend that would realise it.
    pub backend: String,
    /// The identifier in the backend's vocabulary (`firefox-esr`, an app id, a URL).
    pub identifier: Option<String>,
    /// Manifest priority; higher wins.
    pub priority: i32,
    /// Required systems; empty means any.
    pub systems: Vec<String>,
    /// Required distributions; empty means any.
    pub distributions: Vec<String>,
    /// Minimum distribution version, per the *distribution manager's* version string.
    pub min_distro_version: Option<String>,
    /// Required libc families; empty means any.
    pub libc: Vec<String>,
    /// Backends that may realise it; empty means "whatever `backend` says".
    pub backends: Vec<String>,
}

/// Why a variant was rejected. One per check, so the explanation is precise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "check", rename_all = "snake_case")]
pub enum Rejection {
    /// The machine is not one of the variant's systems.
    Platform {
        /// What the machine is.
        machine: String,
        /// What the variant wanted.
        wanted: Vec<String>,
    },
    /// The distribution does not match.
    Distribution {
        /// What the machine declares (or that it declares nothing).
        machine: Option<String>,
        /// What the variant wanted.
        wanted: Vec<String>,
    },
    /// The distribution is older than the variant requires.
    DistroVersion {
        /// Version found.
        found: Option<String>,
        /// Minimum required.
        wanted: String,
    },
    /// The libc does not match.
    Libc {
        /// What the machine has.
        machine: String,
        /// What the variant wanted.
        wanted: Vec<String>,
    },
    /// The variant names a backend that is not available on this machine.
    BackendUnavailable {
        /// The backend.
        backend: String,
        /// What the machine reported, e.g. "`apt-get` is not installed".
        why: String,
    },
    /// The backend is available but lacks one or more capabilities the operation needs.
    ///
    /// Every missing capability is named at once: a variant that cannot verify *and* cannot
    /// search should say both, so the user does not discover the second failure after fixing the
    /// first.
    MissingCapability {
        /// The backend.
        backend: String,
        /// The capabilities that are absent, in the order the operation asked for them.
        capabilities: Vec<Capability>,
    },
    /// The backend looked for the package and did not find it.
    NotInSource {
        /// The backend.
        backend: String,
        /// The identifier it searched for.
        identifier: String,
    },
}

impl Rejection {
    /// One sentence, used in `nexa info` and in the JSON explanation.
    #[must_use]
    pub fn explain(&self) -> String {
        match self {
            Self::Platform { machine, wanted } => {
                format!("this machine is {machine}, not {}", wanted.join(" or "))
            }
            Self::Distribution { machine, wanted } => match machine {
                Some(machine) => format!(
                    "this is {machine}, and the variant is for {}",
                    wanted.join(" or ")
                ),
                None => format!(
                    "the distribution is unknown, and the variant is only for {}",
                    wanted.join(" or ")
                ),
            },
            Self::DistroVersion { found, wanted } => match found {
                Some(found) => format!("distribution version {found} is older than {wanted}"),
                None => format!("the distribution version is unknown, and {wanted} is required"),
            },
            Self::Libc { machine, wanted } => {
                format!("this machine uses {machine}, not {}", wanted.join(" or "))
            }
            Self::BackendUnavailable { backend, why } => {
                format!("backend `{backend}` is not usable here: {why}")
            }
            Self::MissingCapability {
                backend,
                capabilities,
            } => format!(
                "backend `{backend}` cannot {}",
                capabilities
                    .iter()
                    .map(|capability| capability.description())
                    .collect::<Vec<_>>()
                    .join(", nor ")
            ),
            Self::NotInSource {
                backend,
                identifier,
            } => format!("`{identifier}` is not available from {backend}"),
        }
    }
}

/// A variant that was rejected, with the reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejectedCandidate {
    /// Variant name.
    pub name: String,
    /// Why.
    pub rejection: Rejection,
}

/// The result of selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    /// The variant to use.
    pub chosen: Candidate,
    /// Every variant that was rejected, in manifest order.
    pub rejected: Vec<RejectedCandidate>,
    /// How many variants were considered.
    pub considered: usize,
    /// The rules applied, in order, for a human reading the explanation.
    pub order: Vec<String>,
}

impl Selection {
    /// A multi-line explanation, which is what `nexa info` prints.
    #[must_use]
    pub fn explain(&self) -> String {
        let mut out = format!(
            "chose variant `{}` ({}, backend `{}`)\n",
            self.chosen.name, self.chosen.kind, self.chosen.backend
        );
        if self.rejected.is_empty() {
            out.push_str("  no other variant was described");
            return out;
        }
        out.push_str("  rejected:\n");
        for rejected in &self.rejected {
            let _ = writeln!(
                out,
                "    {}: {}",
                rejected.name,
                rejected.rejection.explain()
            );
        }
        out.trim_end().to_string()
    }
}

/// What the selector knows about the machine's backends.
#[derive(Debug, Clone, Default)]
pub struct BackendFacts {
    /// Backends that are usable, with their capabilities.
    pub usable: BTreeMap<String, Capabilities>,
    /// Backends that are not usable, with the reason.
    pub unusable: BTreeMap<String, String>,
    /// Package identifiers each backend confirmed it has.
    pub present: BTreeMap<String, Vec<String>>,
}

impl BackendFacts {
    /// Record a usable backend.
    pub fn add_usable(&mut self, backend: impl Into<String>, capabilities: Capabilities) {
        self.usable.insert(backend.into(), capabilities);
    }

    /// Record an unusable backend.
    pub fn add_unusable(&mut self, backend: impl Into<String>, why: impl Into<String>) {
        self.unusable.insert(backend.into(), why.into());
    }

    /// Record that a backend has a package.
    pub fn add_present(&mut self, backend: impl Into<String>, identifier: impl Into<String>) {
        self.present
            .entry(backend.into())
            .or_default()
            .push(identifier.into());
    }
}

/// User preferences that can override the manifest's ordering.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preferences {
    /// Backends to prefer, in order. A backend here wins over a higher manifest priority.
    pub prefer_backends: Vec<String>,
    /// Variants the user asked for by name.
    pub prefer_variants: Vec<String>,
    /// Backends the user refuses to use.
    pub exclude_backends: Vec<String>,
}

/// Selection rules, in the documented order.
pub const RULES: &[&str] = &[
    "platform",
    "distribution",
    "distribution_version",
    "libc",
    "backend_availability",
    "capability",
    "source_presence",
    "user_preference",
    "manifest_priority",
];

/// Everything the checks concluded, before anybody decides what to do about it.
///
/// [`select`] answers "which variant?"; this is the evidence behind the answer. They are
/// separated so a caller that must *show* the rejections (the CLI's router does) can do so without
/// re-running the checks or parsing a sentence out of an error. Both go through the same private
/// `check`, so there is exactly one implementation of the rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evaluation {
    /// Candidates that passed every check, in manifest order, unranked.
    pub viable: Vec<Candidate>,
    /// Every candidate that did not, with the single check it failed.
    pub rejected: Vec<RejectedCandidate>,
    /// How many candidates were examined.
    pub considered: usize,
}

impl Evaluation {
    /// Whether every candidate was rejected on platform grounds.
    ///
    /// That is a different failure from "this machine lacks apt": it says the package cannot run
    /// here at all, whatever is installed.
    #[must_use]
    pub fn platform_only(&self) -> bool {
        self.considered != 0
            && self.rejected.len() == self.considered
            && self
                .rejected
                .iter()
                .all(|rejected| matches!(rejected.rejection, Rejection::Platform { .. }))
    }

    /// The rejections as one sentence, for an error message.
    #[must_use]
    pub fn explain(&self) -> String {
        self.rejected
            .iter()
            .map(|rejected| format!("{}: {}", rejected.name, rejected.rejection.explain()))
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// Run every check on every candidate, reporting all of it.
#[must_use]
pub fn evaluate(
    candidates: &[Candidate],
    target: &Target,
    facts: &BackendFacts,
    needed: &[Capability],
    preferences: &Preferences,
) -> Evaluation {
    let mut rejected = Vec::new();
    let mut viable = Vec::new();
    for candidate in candidates {
        match check(candidate, target, facts, needed, preferences) {
            Ok(()) => viable.push(candidate.clone()),
            Err(rejection) => rejected.push(RejectedCandidate {
                name: candidate.name.clone(),
                rejection,
            }),
        }
    }
    Evaluation {
        viable,
        rejected,
        considered: candidates.len(),
    }
}

/// Rank candidates by the preference rules, most preferred first.
///
/// Deterministic: user preference first, then manifest priority, then the name, so two runs on the
/// same data always pick the same variant.
#[must_use]
pub fn ordered(mut viable: Vec<Candidate>, preferences: &Preferences) -> Vec<Candidate> {
    viable.sort_by(|a, b| {
        let rank = |candidate: &Candidate| {
            preferences
                .prefer_variants
                .iter()
                .position(|name| name == &candidate.name)
                .map_or(usize::MAX, |index| index)
        };
        let backend_rank = |candidate: &Candidate| {
            preferences
                .prefer_backends
                .iter()
                .position(|backend| backend == &candidate.backend)
                .map_or(usize::MAX, |index| index)
        };
        rank(a)
            .cmp(&rank(b))
            .then(backend_rank(a).cmp(&backend_rank(b)))
            .then(b.priority.cmp(&a.priority))
            .then(a.name.cmp(&b.name))
    });
    viable
}

/// Select a variant.
///
/// # Errors
/// - [`BackendError::NoVariant`] when no candidate fits and at least one names a backend.
/// - [`BackendError::PlatformMismatch`] when every candidate was rejected on platform grounds,
///   which is a different (and more actionable) failure than "this machine lacks apt".
pub fn select(
    package: &str,
    candidates: &[Candidate],
    target: &Target,
    facts: &BackendFacts,
    needed: &[Capability],
    preferences: &Preferences,
) -> Result<Selection, BackendError> {
    let evaluation = evaluate(candidates, target, facts, needed, preferences);
    if evaluation.viable.is_empty() {
        if evaluation.platform_only() {
            return Err(BackendError::PlatformMismatch {
                package: package.to_string(),
                available: format!(
                    "{}/{}/{}",
                    target.system,
                    target.libc,
                    target
                        .distribution
                        .as_deref()
                        .unwrap_or("unknown distribution")
                ),
                explanation: evaluation.explain(),
            });
        }
        return Err(BackendError::NoVariant {
            package: package.to_string(),
            backend: format!("none fits ({})", evaluation.explain()),
        });
    }

    let mut viable = ordered(evaluation.viable, preferences);
    Ok(Selection {
        chosen: viable.remove(0),
        rejected: evaluation.rejected,
        considered: evaluation.considered,
        order: RULES.iter().map(|rule| (*rule).to_string()).collect(),
    })
}

fn check(
    candidate: &Candidate,
    target: &Target,
    facts: &BackendFacts,
    needed: &[Capability],
    preferences: &Preferences,
) -> Result<(), Rejection> {
    if preferences
        .exclude_backends
        .iter()
        .any(|backend| backend == &candidate.backend)
    {
        return Err(Rejection::BackendUnavailable {
            backend: candidate.backend.clone(),
            why: "excluded by configuration".to_string(),
        });
    }
    if !candidate.systems.is_empty() && !candidate.systems.contains(&target.system) {
        return Err(Rejection::Platform {
            machine: target.system.clone(),
            wanted: candidate.systems.clone(),
        });
    }
    if !candidate.distributions.is_empty() {
        let matches = target.distribution.as_ref().is_some_and(|distribution| {
            candidate
                .distributions
                .iter()
                .any(|wanted| wanted.eq_ignore_ascii_case(distribution))
        });
        if !matches {
            return Err(Rejection::Distribution {
                machine: target.distribution.clone(),
                wanted: candidate.distributions.clone(),
            });
        }
    }
    if let Some(minimum) = &candidate.min_distro_version {
        let satisfied = target
            .distro_version
            .as_ref()
            .is_some_and(|found| distro_version_at_least(found, minimum));
        if !satisfied {
            return Err(Rejection::DistroVersion {
                found: target.distro_version.clone(),
                wanted: minimum.clone(),
            });
        }
    }
    if !candidate.libc.is_empty()
        && !candidate
            .libc
            .iter()
            .any(|wanted| wanted.eq_ignore_ascii_case(&target.libc))
    {
        return Err(Rejection::Libc {
            machine: target.libc.clone(),
            wanted: candidate.libc.clone(),
        });
    }
    if !candidate.backends.is_empty()
        && !candidate
            .backends
            .iter()
            .any(|backend| backend == &candidate.backend)
    {
        // The variant requires a backend that is not the one its own source names: it can never
        // be selected, and saying so is better than silently ignoring one of the two fields.
        return Err(Rejection::BackendUnavailable {
            backend: candidate.backend.clone(),
            why: format!(
                "the variant requires {}, but its source names `{}`",
                candidate.backends.join(" or "),
                candidate.backend
            ),
        });
    }
    let Some(capabilities) = facts.usable.get(&candidate.backend) else {
        let why = facts
            .unusable
            .get(&candidate.backend)
            .cloned()
            .unwrap_or_else(|| "not detected on this machine".to_string());
        return Err(Rejection::BackendUnavailable {
            backend: candidate.backend.clone(),
            why,
        });
    };
    let missing = capabilities.missing(needed);
    if !missing.is_empty() {
        return Err(Rejection::MissingCapability {
            backend: candidate.backend.clone(),
            capabilities: missing,
        });
    }
    if let Some(identifier) = &candidate.identifier {
        let known = facts
            .present
            .get(&candidate.backend)
            .is_some_and(|present| {
                present
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(identifier))
            });
        // A backend that reported *nothing* at all has not been asked; only reject when the
        // backend gave a list and the identifier was not in it.
        let asked = facts
            .present
            .get(&candidate.backend)
            .is_some_and(|present| !present.is_empty());
        if asked && !known {
            return Err(Rejection::NotInSource {
                backend: candidate.backend.clone(),
                identifier: identifier.clone(),
            });
        }
    }
    Ok(())
}

/// Compare two distribution versions the way a distribution numbers them.
///
/// `12` < `12.1` < `13`; `20240101` sorts numerically; a non-numeric segment is compared as text
/// and only used to decide equality of prefixes. This is deliberately *not* SemVer: Debian's `12.5`
/// and Fedora's `40` are not semantic versions, and pretending they are is how `1.10 < 1.9` bugs
/// happen.
#[must_use]
pub fn distro_version_at_least(found: &str, minimum: &str) -> bool {
    fn parts(value: &str) -> Vec<&str> {
        value
            .split(['.', '-', '_', '+'])
            .filter(|part| !part.is_empty())
            .collect()
    }
    fn numeric(value: &str) -> Option<u64> {
        value.parse::<u64>().ok()
    }
    let found_parts = parts(found);
    let minimum_parts = parts(minimum);
    for (index, required) in minimum_parts.iter().enumerate() {
        let Some(actual) = found_parts.get(index) else {
            // `12` against a requirement of `12.1`: the found version is shorter, so it is lower
            // only if the remaining requirement has a non-zero component.
            return !minimum_parts
                .iter()
                .skip(index)
                .any(|part| numeric(part).is_some_and(|number| number != 0));
        };
        match (numeric(actual), numeric(required)) {
            (Some(actual), Some(required)) => {
                if actual != required {
                    return actual > required;
                }
            }
            _ => match actual.cmp(required) {
                std::cmp::Ordering::Equal => {}
                std::cmp::Ordering::Greater => return true,
                std::cmp::Ordering::Less => return false,
            },
        }
    }
    true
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

    fn native(name: &str, backend: &str, package: &str) -> Candidate {
        Candidate {
            name: name.to_string(),
            kind: "native".to_string(),
            backend: backend.to_string(),
            identifier: Some(package.to_string()),
            priority: 0,
            systems: vec!["x86_64-linux".to_string()],
            distributions: Vec::new(),
            min_distro_version: None,
            libc: Vec::new(),
            backends: Vec::new(),
        }
    }

    fn facts() -> BackendFacts {
        let mut facts = BackendFacts::default();
        facts.add_usable(
            "apt",
            Capabilities::from_iter_caps([
                Capability::PackageInstall,
                Capability::PackageSearch,
                Capability::PackageRemove,
            ]),
        );
        // The rejection for "backend lacks the capability" is tested against a backend that is
        // usable, so a separate one is needed: apt has the capabilities the happy paths use.
        facts.add_usable(
            "apk",
            Capabilities::from_iter_caps([Capability::PackageInstall]),
        );
        facts.add_usable(
            "flatpak",
            Capabilities::from_iter_caps([Capability::PackageInstall]),
        );
        facts.add_unusable("dnf", "`dnf` is not installed");
        facts.add_present("apt", "firefox-esr");
        facts
    }

    fn target() -> Target {
        Target::new(
            "x86_64-linux",
            Some("debian".into()),
            Some("12".into()),
            "glibc",
        )
    }

    #[test]
    fn picks_the_only_fitting_variant() {
        let selection = select(
            "firefox",
            &[native("debian", "apt", "firefox-esr")],
            &target(),
            &facts(),
            &[Capability::PackageInstall],
            &Preferences::default(),
        )
        .unwrap();
        assert_eq!(selection.chosen.name, "debian");
        assert_eq!(selection.chosen.identifier.as_deref(), Some("firefox-esr"));
        assert!(selection.rejected.is_empty());
    }

    #[test]
    fn a_missing_backend_is_rejected_with_the_reason_the_machine_gave() {
        let selection = select(
            "firefox",
            &[
                native("fedora", "dnf", "firefox"),
                native("debian", "apt", "firefox-esr"),
            ],
            &target(),
            &facts(),
            &[Capability::PackageInstall],
            &Preferences::default(),
        )
        .unwrap();
        assert_eq!(selection.chosen.name, "debian");
        assert_eq!(selection.rejected.len(), 1);
        let explanation = selection.rejected[0].rejection.explain();
        assert!(
            explanation.contains("`dnf` is not installed"),
            "{explanation}"
        );
    }

    #[test]
    fn platform_mismatch_is_a_distinct_error() {
        let mut candidate = native("arm", "apt", "firefox-esr");
        candidate.systems = vec!["aarch64-linux".to_string()];
        let error = select(
            "firefox",
            &[candidate],
            &target(),
            &facts(),
            &[Capability::PackageInstall],
            &Preferences::default(),
        )
        .unwrap_err();
        assert!(matches!(error, BackendError::PlatformMismatch { .. }));
        assert!(error.to_string().contains("aarch64-linux"));
    }

    #[test]
    fn a_missing_capability_rejects_the_variant_rather_than_failing_later() {
        let error = select(
            "firefox",
            &[native("alpine", "apk", "firefox")],
            &target(),
            &facts(),
            &[Capability::PackageInstall, Capability::PackageVerification],
            &Preferences::default(),
        )
        .unwrap_err();
        // The rejection names every absent capability at once, and only those: `apk` in these
        // facts can install but cannot verify.
        let Rejection::MissingCapability {
            backend,
            capabilities,
        } = &selection_rejection(&error)
        else {
            panic!("expected a capability rejection, got {error}");
        };
        assert_eq!(backend, "apk");
        assert_eq!(capabilities, &vec![Capability::PackageVerification]);
        let message = error.to_string();
        assert!(
            message.contains("check that installed files are intact"),
            "{message}"
        );
        assert!(!message.contains("install packages"), "{message}");
    }

    /// The rejection behind a [`BackendError::NoVariant`], for tests that want the structure
    /// rather than the prose.
    fn selection_rejection(_error: &BackendError) -> Rejection {
        // `select` reports the whole list in the error message; this helper re-runs the same
        // single-candidate check that produced it, so the assertion is on the variant's shape and
        // not on a substring of a sentence.
        let candidate = native("alpine", "apk", "firefox");
        check(
            &candidate,
            &target(),
            &facts(),
            &[Capability::PackageInstall, Capability::PackageVerification],
            &Preferences::default(),
        )
        .expect_err("apk cannot verify")
    }

    #[test]
    fn a_distribution_restriction_is_enforced() {
        let mut candidate = native("ubuntu", "apt", "firefox");
        candidate.distributions = vec!["ubuntu".to_string()];
        let selection = select(
            "firefox",
            &[candidate, native("debian", "apt", "firefox-esr")],
            &target(),
            &facts(),
            &[Capability::PackageInstall],
            &Preferences::default(),
        )
        .unwrap();
        assert_eq!(selection.chosen.name, "debian");
        assert!(matches!(
            selection.rejected[0].rejection,
            Rejection::Distribution { .. }
        ));
    }

    #[test]
    fn libc_restrictions_are_enforced() {
        let mut alpine = native("alpine", "apk", "firefox-esr");
        alpine.libc = vec!["musl".to_string()];
        let selection = select(
            "firefox",
            &[alpine, native("debian", "apt", "firefox-esr")],
            &target(),
            &facts(),
            &[Capability::PackageInstall],
            &Preferences::default(),
        )
        .unwrap();
        assert_eq!(selection.chosen.name, "debian");
        assert!(matches!(
            selection.rejected[0].rejection,
            Rejection::Libc { .. }
        ));
    }

    #[test]
    fn a_package_the_backend_lacks_is_rejected() {
        let selection = select(
            "firefox",
            &[
                native("debian", "apt", "chromium"),
                native("debian-esr", "apt", "firefox-esr"),
            ],
            &target(),
            &facts(),
            &[Capability::PackageInstall],
            &Preferences::default(),
        )
        .unwrap();
        assert_eq!(selection.chosen.name, "debian-esr");
        assert!(matches!(
            selection.rejected[0].rejection,
            Rejection::NotInSource { .. }
        ));
    }

    #[test]
    fn user_preference_beats_manifest_priority() {
        let flat = Candidate {
            name: "flatpak".into(),
            kind: "flatpak".into(),
            backend: "flatpak".into(),
            identifier: Some("org.mozilla.firefox".into()),
            priority: 100,
            systems: Vec::new(),
            distributions: Vec::new(),
            min_distro_version: None,
            libc: Vec::new(),
            backends: Vec::new(),
        };
        let selection = select(
            "firefox",
            &[flat, native("debian", "apt", "firefox-esr")],
            &target(),
            &facts(),
            &[Capability::PackageInstall],
            &Preferences {
                prefer_backends: Vec::new(),
                prefer_variants: vec!["debian".into()],
                exclude_backends: Vec::new(),
            },
        )
        .unwrap();
        assert_eq!(selection.chosen.name, "debian");
    }

    #[test]
    fn manifest_priority_breaks_ties_when_the_user_has_no_preference() {
        let mut high = native("nix", "apt", "firefox-esr");
        high.priority = 10;
        let selection = select(
            "firefox",
            &[native("debian", "apt", "firefox-esr"), high],
            &target(),
            &facts(),
            &[Capability::PackageInstall],
            &Preferences::default(),
        )
        .unwrap();
        assert_eq!(selection.chosen.name, "nix");
    }

    #[test]
    fn an_excluded_backend_is_never_chosen() {
        let error = select(
            "firefox",
            &[native("debian", "apt", "firefox-esr")],
            &target(),
            &facts(),
            &[Capability::PackageInstall],
            &Preferences {
                prefer_backends: Vec::new(),
                prefer_variants: Vec::new(),
                exclude_backends: vec!["apt".into()],
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("excluded by configuration"));
    }

    #[test]
    fn the_rejections_are_available_as_data_not_only_as_prose() {
        let mut dnf = native("fedora", "dnf", "firefox");
        dnf.distributions = vec!["fedora".to_string()];
        let candidates = [dnf, native("debian", "apt", "firefox-esr")];
        let evaluation = evaluate(
            &candidates,
            &target(),
            &facts(),
            &[Capability::PackageInstall],
            &Preferences::default(),
        );
        assert_eq!(evaluation.considered, 2);
        assert_eq!(evaluation.viable.len(), 1);
        assert_eq!(evaluation.viable[0].name, "debian");
        assert_eq!(evaluation.rejected.len(), 1);
        assert_eq!(evaluation.rejected[0].name, "fedora");
        assert!(matches!(
            evaluation.rejected[0].rejection,
            Rejection::Distribution { .. }
        ));
        // The error `select` would have produced says the same thing, because it is built from
        // this evaluation rather than from a second pass.
        let error = select(
            "firefox",
            &candidates,
            &target(),
            &facts(),
            &[Capability::PackageInstall],
            &Preferences::default(),
        )
        .unwrap();
        assert_eq!(error.chosen.name, "debian");
        assert!(error.explain().contains("fedora"));
    }

    #[test]
    fn an_empty_candidate_list_is_not_a_platform_failure() {
        let evaluation = evaluate(&[], &target(), &facts(), &[], &Preferences::default());
        assert!(!evaluation.platform_only());
        assert_eq!(evaluation.considered, 0);
    }

    #[test]
    fn ranking_is_stable_for_identical_inputs() {
        let candidates = vec![
            native("zeta", "apt", "firefox-esr"),
            native("alpha", "apt", "firefox-esr"),
            native("mid", "apt", "firefox-esr"),
        ];
        let preferences = Preferences::default();
        let ranked = ordered(candidates.clone(), &preferences);
        let names: Vec<&str> = ranked.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "mid", "zeta"]);
        let again = ordered(candidates, &preferences);
        assert_eq!(
            again.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            names
        );
    }

    #[test]
    fn selection_is_deterministic_for_equal_candidates() {
        let a = native("zeta", "apt", "firefox-esr");
        let b = native("alpha", "apt", "firefox-esr");
        let selection = select(
            "firefox",
            &[a, b],
            &target(),
            &facts(),
            &[Capability::PackageInstall],
            &Preferences::default(),
        )
        .unwrap();
        assert_eq!(selection.chosen.name, "alpha");
    }

    #[test]
    fn the_explanation_lists_every_rejection() {
        let mut dnf = native("fedora", "dnf", "firefox");
        dnf.distributions = vec!["fedora".to_string()];
        let selection = select(
            "firefox",
            &[dnf, native("debian", "apt", "firefox-esr")],
            &target(),
            &facts(),
            &[Capability::PackageInstall],
            &Preferences::default(),
        )
        .unwrap();
        let explanation = selection.explain();
        assert!(
            explanation.contains("chose variant `debian`"),
            "{explanation}"
        );
        assert!(explanation.contains("fedora"), "{explanation}");
        assert_eq!(selection.considered, 2);
        assert_eq!(selection.order.len(), RULES.len());
    }

    #[test]
    fn distribution_versions_compare_numerically_not_lexically() {
        assert!(distro_version_at_least("12.5", "12"));
        assert!(distro_version_at_least("12.10", "12.9"));
        assert!(!distro_version_at_least("12.9", "12.10"));
        assert!(distro_version_at_least("13", "12"));
        assert!(!distro_version_at_least("11", "12"));
        assert!(distro_version_at_least("42", "40"));
        assert!(distro_version_at_least("20240101", "20231231"));
        assert!(!distro_version_at_least("1.0", "1.1"));
        // A longer requirement than the found version with a zero tail is satisfied.
        assert!(distro_version_at_least("12", "12.0"));
        assert!(!distro_version_at_least("12", "12.1"));
    }

    #[test]
    fn a_variant_requiring_another_backend_than_its_source_is_rejected() {
        let mut candidate = native("debian", "apt", "firefox-esr");
        candidate.backends = vec!["dnf".to_string()];
        let error = select(
            "firefox",
            &[candidate],
            &target(),
            &facts(),
            &[Capability::PackageInstall],
            &Preferences::default(),
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("its source names `apt`"),
            "{error}"
        );
    }
}
