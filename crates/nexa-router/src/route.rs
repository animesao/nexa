//! The router itself, and the value it answers with.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use nexa_backend::{
    BackendFacts, Candidate, Capabilities, Capability, Preferences, Rejection, Target, evaluate,
    ordered,
};
use nexa_manifest::{ManifestV2, Variant};
use nexa_platform::BackendId;
use serde::Serialize;

use crate::error::{RouteError, SelectionFailure};
use crate::target::{facts_of, is_known_backend, known_backends, target_of};
use crate::variants::{Unrepresentable, candidate_of, identifier_of};

/// Which capabilities an operation needs before it may claim it can be done.
///
/// These are the minimums the *router* insists on, and they are deliberately about the operation a
/// user asked for rather than about the backend: an install that cannot be verified afterwards is
/// still an install, so `verify` is not required here, but a removal needs the ability to remove.
#[must_use]
pub fn needed_capabilities(operation: Operation) -> Vec<Capability> {
    match operation {
        Operation::Install => vec![Capability::PackageInstall],
        Operation::Remove => vec![Capability::PackageRemove],
        Operation::Upgrade => vec![Capability::PackageUpgrade],
        Operation::Inspect => Vec::new(),
    }
}

/// What the user is about to do. The router needs it because capabilities are per-operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Operation {
    /// Put a package on the machine.
    Install,
    /// Take one off.
    Remove,
    /// Replace one with a newer version.
    Upgrade,
    /// Ask a question: search, info, list. Requires nothing.
    Inspect,
}

impl Operation {
    /// Lowercase name, for messages and JSON.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Remove => "remove",
            Self::Upgrade => "upgrade",
            Self::Inspect => "inspect",
        }
    }
}

/// Where the package comes from, as the route reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    /// Built and published by Nexa from a pinned flake attribute.
    Nexa {
        /// Flake reference.
        flake: String,
        /// Attribute inside it.
        attribute: String,
    },
    /// A pinned flake attribute Nexa does not build.
    Nix {
        /// Flake reference.
        flake: String,
        /// Attribute inside it.
        attribute: String,
    },
    /// A package the distribution's own manager installs.
    Native {
        /// Manager, in Nexa's vocabulary (`apt`, `dnf`, …).
        backend: String,
        /// The manager's name for the package.
        package: String,
    },
    /// A Flatpak application.
    Flatpak {
        /// Application id.
        id: String,
        /// Remote it comes from, when the manifest pinned one.
        remote: Option<String>,
    },
    /// A Snap.
    Snap {
        /// Snap name.
        name: String,
    },
    /// An AppImage artifact.
    Appimage {
        /// Canonical URL.
        url: String,
        /// SRI digest the file must match.
        hash: Option<String>,
    },
}

impl Source {
    /// The source of a manifest variant, or `None` for a kind this router does not know.
    #[must_use]
    pub fn of(variant: &Variant) -> Option<Self> {
        let source = &variant.source;
        Some(match source.kind {
            nexa_manifest::SourceKindV2::Nexa => Self::Nexa {
                flake: source.flake.clone()?,
                attribute: source.attribute.clone()?,
            },
            nexa_manifest::SourceKindV2::Nix => Self::Nix {
                flake: source.flake.clone()?,
                attribute: source.attribute.clone()?,
            },
            nexa_manifest::SourceKindV2::Native => Self::Native {
                backend: source.backend.clone()?,
                package: source.package.clone().or_else(|| source.id.clone())?,
            },
            nexa_manifest::SourceKindV2::Flatpak => Self::Flatpak {
                id: source.id.clone()?,
                remote: source.remote.clone(),
            },
            nexa_manifest::SourceKindV2::Snap => Self::Snap {
                name: source.id.clone()?,
            },
            nexa_manifest::SourceKindV2::Appimage => Self::Appimage {
                url: source.url.clone()?,
                hash: source.hash.clone(),
            },
        })
    }

    /// One line, for a terminal.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Nexa { flake, attribute } => format!("built by Nexa from {flake}#{attribute}"),
            Self::Nix { flake, attribute } => format!("the flake {flake}#{attribute}"),
            Self::Native { backend, package } => format!("{package} from {backend}"),
            Self::Flatpak { id, remote } => remote.as_ref().map_or_else(
                || format!("the Flatpak {id}"),
                |remote| format!("the Flatpak {id} from {remote}"),
            ),
            Self::Snap { name } => format!("the snap {name}"),
            Self::Appimage { url, .. } => format!("the AppImage at {url}"),
        }
    }
}

/// How firmly the user's flags bind the choice.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Strictness {
    /// Neither flag was given: the manifest's order and the machine's facts decide.
    #[default]
    Free,
    /// `--backend` and/or `--variant` restrict the field. Anything else is a structural error,
    /// never a quiet substitution.
    Restricted(Override),
    /// An explicit choice that must be honoured, used by the fallback procedure once the user has
    /// confirmed it.
    Only(Override),
}

/// What the user asked for, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Override {
    /// `--backend`.
    pub backend: Option<String>,
    /// `--variant`.
    pub variant: Option<String>,
}

impl Override {
    /// Whether nothing was asked for.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.backend.is_none() && self.variant.is_none()
    }
}

/// Everything the router needs for one decision.
#[derive(Debug, Clone)]
pub struct Request<'a> {
    /// Package id, for messages.
    pub package: &'a str,
    /// The manifest, as read through the trust-checked repository path.
    pub manifest: &'a ManifestV2,
    /// What the user is doing.
    pub operation: Operation,
    /// How the flags bind.
    pub strictness: Strictness,
}

impl Request<'_> {
    /// The selection rules that apply, in order, as the selector documents them.
    ///
    /// Taken from `nexa_backend::select::RULES` rather than restated, so a route's explanation
    /// cannot describe a check that no longer runs.
    #[must_use]
    pub fn rules(&self) -> Vec<String> {
        nexa_backend::select::RULES
            .iter()
            .map(|rule| (*rule).to_string())
            .collect()
    }
}

/// Conditions a user should be told about but that do not change the route.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Warnings {
    /// Plain sentences, in the order they should be read.
    pub messages: Vec<String>,
}

impl Warnings {
    /// Record one.
    pub fn push(&mut self, message: impl Into<String>) {
        self.messages.push(message.into());
    }

    /// Whether there is nothing to say.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }
}

/// The answer: which variant, which backend, which package, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Route {
    /// Package id.
    pub package: String,
    /// What was being done.
    pub operation: Operation,
    /// The variant the manifest would have chosen, by name.
    pub variant: String,
    /// What kind of source it is (`nexa`, `nix`, `native`, `flatpak`, `snap`, `appimage`).
    pub kind: String,
    /// The backend that will realise it.
    pub backend: String,
    /// The identifier in that backend's own vocabulary.
    pub identifier: String,
    /// Where it comes from.
    pub source: Source,
    /// Version the manifest declares.
    pub version: String,
    /// What the backend must be able to do for this operation.
    pub capabilities: Vec<Capability>,
    /// Capabilities the chosen backend has on this machine, for the "what will be missing" view.
    pub available_capabilities: Vec<Capability>,
    /// Whether the change will need root.
    pub needs_privilege: bool,
    /// Whether anything else happened: a broken sibling variant, a preference that was ignored.
    pub warnings: Warnings,
    /// Every other variant and why it lost, as data.
    pub rejected: Vec<RejectionRow>,
    /// The rules that were applied, in order.
    pub order: Vec<String>,
    /// Whether this route was chosen by an explicit user flag rather than by the rules.
    pub explicit: bool,
}

impl Route {
    /// One line: `firefox 128.0.0 via apt (variant `debian`)`.
    #[must_use]
    pub fn summary(&self) -> String {
        format!(
            "{} {} via {} (variant `{}`)",
            self.package, self.version, self.backend, self.variant
        )
    }

    /// A multi-line explanation, for `nexa info` and for the plan header of an install.
    #[must_use]
    pub fn explain(&self) -> String {
        let mut out = format!(
            "{} {} — variant `{}` uses {} (backend `{}`)\n",
            self.package,
            self.version,
            self.variant,
            self.source.describe(),
            self.backend
        );
        let _ = writeln!(out, "  package     {}", self.identifier);
        if !self.capabilities.is_empty() {
            let _ = writeln!(
                out,
                "  needs       {}",
                self.capabilities
                    .iter()
                    .map(|capability| capability.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if self.needs_privilege {
            out.push_str("  privilege   root, or an elevator Nexa will not use on its own\n");
        }
        if self.rejected.is_empty() {
            out.push_str("  no other variant was described\n");
        } else {
            out.push_str("  rejected:\n");
            for row in &self.rejected {
                let _ = writeln!(out, "    {}: {}", row.variant, row.reason);
            }
        }
        for message in &self.warnings.messages {
            let _ = writeln!(out, "  note        {message}");
        }
        out.trim_end().to_string()
    }
}

/// A route, and what else the machine could have done.
///
/// Returned by [`Router::decide`] so a caller can present the alternatives and only then commit:
/// the fallback procedure offers one of these, and `nexa install` prints them when the flags are
/// free and the user has a preference recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Decision {
    /// The choice the rules made.
    pub route: Route,
    /// Other variants that are usable here, ranked, best first.
    pub alternatives: Vec<RejectionRow>,
    /// Variants that are not usable here, and why. The same list as `route.rejected`.
    pub refused: Vec<RejectionRow>,
}

impl Decision {
    /// The route, discarding the alternatives.
    ///
    /// # Errors
    /// Never: the route was already decided. This exists so the type can be used where only the
    /// answer is wanted, and reads as a conversion rather than a `unwrap`.
    pub fn into_route(self) -> Result<Route, RouteError> {
        Ok(self.route)
    }
}

/// One rejected variant, as the route reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RejectionRow {
    /// Variant name.
    pub variant: String,
    /// Which check failed, as a stable machine name.
    pub check: String,
    /// The same, in a sentence.
    pub reason: String,
}

fn check_name(rejection: &Rejection) -> &'static str {
    match rejection {
        Rejection::Platform { .. } => "platform",
        Rejection::Distribution { .. } => "distribution",
        Rejection::DistroVersion { .. } => "distribution_version",
        Rejection::Libc { .. } => "libc",
        Rejection::BackendUnavailable { .. } => "backend_availability",
        Rejection::MissingCapability { .. } => "capability",
        Rejection::NotInSource { .. } => "source_presence",
    }
}

/// The router. Holds the machine's facts, so a command that routes several packages does not
/// detect twice.
#[derive(Debug, Clone)]
pub struct Router {
    target: Target,
    facts: BackendFacts,
    /// Backends whose *code* Nexa has, as opposed to what this machine has.
    known: Vec<&'static str>,
}

impl Router {
    /// Build from what the machine reported, plus the presence information the caller obtained.
    ///
    /// `present` is what the caller asked the backends: `{"apt": ["firefox-esr"]}`. Passing an
    /// empty map means "nobody was asked", which `select` treats as "unknown" rather than "absent"
    /// — the difference between a rejection and a silence.
    #[must_use]
    pub fn new(
        report: &nexa_platform::PlatformReport,
        present: BTreeMap<String, Vec<String>>,
    ) -> Self {
        let mut facts = facts_of(report);
        facts.present = present;
        Self {
            target: target_of(&report.platform),
            facts,
            known: known_backends(),
        }
    }

    /// Build from parts, for tests and for callers that already know the facts.
    #[must_use]
    pub fn from_parts(target: Target, facts: BackendFacts) -> Self {
        Self {
            target,
            facts,
            known: known_backends(),
        }
    }

    /// What the machine looks like to the selector.
    #[must_use]
    pub fn target(&self) -> &Target {
        &self.target
    }

    /// What each backend reported.
    #[must_use]
    pub fn facts(&self) -> &BackendFacts {
        &self.facts
    }

    /// Record that a backend confirmed it has a package.
    ///
    /// Called after asking a backend, so the "not in source" rule has evidence instead of a guess.
    pub fn confirm_present(&mut self, backend: &str, identifier: &str) {
        self.facts.add_present(backend, identifier);
    }

    /// Turn the request's flags into selector preferences.
    fn preferences(&self, request: &Request<'_>) -> Preferences {
        let mut preferences = Preferences::default();
        match &request.strictness {
            Strictness::Free => {}
            Strictness::Restricted(over) | Strictness::Only(over) => {
                if let Some(variant) = &over.variant {
                    preferences.prefer_variants = vec![variant.clone()];
                }
                if let Some(backend) = &over.backend {
                    preferences.prefer_backends = vec![backend.clone()];
                }
            }
        }
        preferences
    }

    /// The capabilities the operation needs, given the variants on offer.
    ///
    /// A `native` variant is installed by this backend, so the operation is exactly the one the
    /// user asked for. A `nexa`/`nix` variant is *built* by Nix first, which needs nothing more
    /// than what the user asked for — the build is the backend's own business — so the same list
    /// applies. The one addition is for upgrades: a manager that cannot upgrade can still install
    /// over the old version only if it can install, and saying so explicitly keeps the rejection
    /// readable.
    fn required(operation: Operation) -> Vec<Capability> {
        needed_capabilities(operation)
    }

    /// Where a package comes from on this machine, with every alternative listed.
    ///
    /// # Errors
    /// [`RouteError`] when the manifest declares no variants, when every variant loses, when a
    /// variant cannot be represented as a candidate, or when the user named a variant or backend
    /// the manifest does not offer.
    pub fn route(&self, request: &Request<'_>) -> Result<Route, RouteError> {
        self.decide(request)?.into_route()
    }

    /// The decision, before it is committed to.
    ///
    /// Everything that can fail has already failed by the time this returns: an explicit variant
    /// that does not exist, a manifest that names a backend Nexa cannot drive, a selection with no
    /// winner. What is left is choosing between the winner and, when the flags allow it, the
    /// alternatives — which [`Decision`] exposes so a caller can ask the user before anything is
    /// executed.
    ///
    /// # Errors
    /// As [`Self::route`].
    pub fn decide(&self, request: &Request<'_>) -> Result<Decision, RouteError> {
        let mut warnings = Warnings::default();
        let variants = request.manifest.all_variants();
        if variants.is_empty() {
            return Err(RouteError::NoVariants {
                package: request.package.to_string(),
            });
        }

        // Convert every variant first, so a broken sibling becomes a warning on a working route
        // rather than a silent disappearance.
        let mut pairs: Vec<(Variant, Candidate)> = Vec::new();
        for variant in &variants {
            match candidate_of(variant) {
                Ok(candidate) => pairs.push((variant.clone(), candidate)),
                Err(reason) => warnings.push(
                    Unrepresentable {
                        variant: variant.name.clone(),
                        reason,
                    }
                    .to_string(),
                ),
            }
        }
        if pairs.is_empty() {
            return Err(RouteError::NoVariants {
                package: request.package.to_string(),
            });
        }

        // A manifest that names a backend Nexa has no code for is a manifest bug. It is reported
        // as a warning *and* left out of the selection, because the selection would otherwise say
        // "not available on this machine", which is true but not the reason.
        let mut candidates: Vec<Candidate> = Vec::new();
        for (variant, candidate) in &pairs {
            if is_known_backend(&candidate.backend) {
                candidates.push(candidate.clone());
            } else {
                warnings.push(format!(
                    "variant `{}` names backend `{}`, which Nexa cannot drive, so it was skipped",
                    variant.name, candidate.backend
                ));
            }
        }
        if candidates.is_empty() {
            let (variant, candidate) = pairs.first().ok_or_else(|| RouteError::NoVariants {
                package: request.package.to_string(),
            })?;
            return Err(RouteError::UnsupportedBackend {
                package: request.package.to_string(),
                variant: variant.name.clone(),
                backend: candidate.backend.clone(),
            });
        }

        // An explicit choice is validated before selection, so the message names the flag the user
        // typed rather than a rejection they did not cause.
        if let Strictness::Restricted(over) | Strictness::Only(over) = &request.strictness {
            self.check_override(request, &pairs, over)?;
        }

        // An exclusively pinned choice narrows the field instead of merely preferring: with a
        // single candidate left, the selection either picks exactly that pair or fails with the
        // reason that pair cannot be used. Preferring alone would let a better-ranked variant win
        // and then have to be refused, which says less than the real reason.
        let candidates = match &request.strictness {
            Strictness::Only(over) => candidates
                .into_iter()
                .filter(|candidate| {
                    over.backend
                        .as_ref()
                        .is_none_or(|backend| &candidate.backend == backend)
                        && over
                            .variant
                            .as_ref()
                            .is_none_or(|variant| &candidate.name == variant)
                })
                .collect(),
            Strictness::Free | Strictness::Restricted(_) => candidates,
        };
        if candidates.is_empty() {
            if let Strictness::Only(over) = &request.strictness {
                return Err(RouteError::PinnedUnavailable {
                    package: request.package.to_string(),
                    backend: over.backend.clone().unwrap_or_default(),
                    variant: over.variant.clone().unwrap_or_default(),
                });
            }
        }

        let preferences = self.preferences(request);
        let needed = Self::required(request.operation);
        let evaluation = evaluate(
            &candidates,
            &self.target,
            &self.facts,
            &needed,
            &preferences,
        );
        if evaluation.viable.is_empty() {
            return Err(RouteError::NoVariant {
                package: request.package.to_string(),
                failure: Box::new(SelectionFailure {
                    package: request.package.to_string(),
                    platform_only: evaluation.platform_only(),
                    rejected: evaluation.rejected,
                    considered: evaluation.considered,
                }),
            });
        }
        // Ranked once: the head is the answer and the tail is the list of alternatives, so the
        // two can never disagree about the order.
        let mut ranked = ordered(evaluation.viable, &preferences);
        let chosen = ranked
            .first()
            .cloned()
            .ok_or_else(|| RouteError::NoVariants {
                package: request.package.to_string(),
            })?;
        ranked.remove(0);

        let variant =
            variant_of(&variants, &chosen.name).ok_or_else(|| RouteError::NoVariants {
                package: request.package.to_string(),
            })?;
        let source = Source::of(variant).ok_or_else(|| RouteError::Unrepresentable {
            package: request.package.to_string(),
            variant: variant.name.clone(),
            reason: "its source does not name anything a backend can act on".to_string(),
        })?;
        let identifier = identifier_of(variant).map_err(|reason| RouteError::Unrepresentable {
            package: request.package.to_string(),
            variant: variant.name.clone(),
            reason,
        })?;

        let available = self
            .facts
            .usable
            .get(&chosen.backend)
            .cloned()
            .unwrap_or_else(Capabilities::none);
        let explicit = match &request.strictness {
            Strictness::Free => false,
            Strictness::Restricted(over) => !over.is_empty(),
            Strictness::Only(_) => true,
        };
        // What the user could have had instead, for the fallback procedure to offer: the usable
        // variants ranked the way the selection ranked them, with the chosen one taken out.
        let rejected: Vec<RejectionRow> = evaluation
            .rejected
            .iter()
            .map(|rejected| RejectionRow {
                variant: rejected.name.clone(),
                check: check_name(&rejected.rejection).to_string(),
                reason: rejected.rejection.explain(),
            })
            .collect();
        let alternatives = ranked
            .into_iter()
            .map(|candidate| RejectionRow {
                variant: candidate.name.clone(),
                check: "viable".to_string(),
                reason: format!("usable here: {} via {}", candidate.kind, candidate.backend),
            })
            .collect();

        Ok(Decision {
            alternatives,
            refused: rejected.clone(),
            route: Route {
                package: request.package.to_string(),
                operation: request.operation,
                variant: chosen.name.clone(),
                kind: chosen.kind.clone(),
                backend: chosen.backend.clone(),
                identifier,
                source,
                version: request.manifest.package.version.to_string(),
                capabilities: needed,
                available_capabilities: available.iter().collect(),
                needs_privilege: Self::needs_privilege(&chosen.backend),
                warnings,
                rejected,
                order: request.rules(),
                explicit,
            },
        })
    }

    /// Route, insisting on one specific backend and variant.
    ///
    /// This is what the explicit fallback procedure uses: it has already told the user which
    /// alternative it proposes, and it must not then choose a different one.
    ///
    /// # Errors
    /// Anything [`Self::route`] returns: pinning narrows the field, so an unusable pair is
    /// reported as the selection failure naming *that* pair's reason, and a pair the manifest does
    /// not describe is [`RouteError::UnknownVariant`] or [`RouteError::UnknownBackend`]. The
    /// [`RouteError::PinnedUnavailable`] guard at the end exists so a future change to the
    /// ranking cannot silently return something the caller did not pin.
    pub fn route_pinned(
        &self,
        request: &Request<'_>,
        backend: &str,
        variant: &str,
    ) -> Result<Route, RouteError> {
        let pinned = Request {
            strictness: Strictness::Only(Override {
                backend: Some(backend.to_string()),
                variant: Some(variant.to_string()),
            }),
            ..request.clone()
        };
        let route = self.route(&pinned)?;
        if route.backend != backend || route.variant != variant {
            return Err(RouteError::PinnedUnavailable {
                package: request.package.to_string(),
                backend: backend.to_string(),
                variant: variant.to_string(),
            });
        }
        Ok(route)
    }

    /// Validate an explicit choice, naming the flag the user typed.
    ///
    /// Two separate questions, and the message differs because the remedies do:
    ///
    /// - **Does the manifest have it?** `--variant fedora` against a package with no `fedora`
    ///   variant is a typo or a misunderstanding about *this package*, and the answer is the list
    ///   of variants it does have.
    /// - **Can this machine use it?** `--variant fedora` on a Debian box is a variant that exists
    ///   and cannot be used, which is a selection failure — the same one the user would have seen
    ///   without the flag, now naming the variant they asked for.
    fn check_override(
        &self,
        request: &Request<'_>,
        pairs: &[(Variant, Candidate)],
        over: &Override,
    ) -> Result<(), RouteError> {
        if let Some(wanted) = &over.variant
            && !pairs.iter().any(|(variant, _)| &variant.name == wanted)
        {
            return Err(RouteError::UnknownVariant {
                package: request.package.to_string(),
                wanted: wanted.clone(),
                available: pairs
                    .iter()
                    .map(|(variant, _)| variant.name.clone())
                    .collect(),
            });
        }
        if let Some(wanted) = &over.backend {
            if !is_known_backend(wanted) {
                return Err(RouteError::UnknownBackend {
                    package: request.package.to_string(),
                    wanted: wanted.clone(),
                    available: self.known.iter().map(|name| (*name).to_string()).collect(),
                });
            }
            let mut offered: Vec<String> = pairs
                .iter()
                .map(|(_, candidate)| candidate.backend.clone())
                .collect();
            offered.sort();
            offered.dedup();
            if !offered.iter().any(|backend| backend == wanted) {
                return Err(RouteError::UnknownBackend {
                    package: request.package.to_string(),
                    wanted: wanted.clone(),
                    available: offered,
                });
            }
        }
        Ok(())
    }

    /// Whether a change through this backend will need root.
    fn needs_privilege(backend: &str) -> bool {
        BackendId::parse(backend).is_some_and(|id| match id {
            BackendId::Apt
            | BackendId::Dnf
            | BackendId::Pacman
            | BackendId::Zypper
            | BackendId::Apk
            | BackendId::Xbps
            | BackendId::Portage => true,
            // Nix may be single-user; Flatpak and Snap install per user by default; AppImage is
            // Nexa's own file in the user's home.
            BackendId::Nix | BackendId::Flatpak | BackendId::Snap | BackendId::AppImage => false,
        })
    }

    /// Every alternative for a package, best first, each with the reason it would be rejected.
    ///
    /// This is the "what else could I have?" view `nexa info` prints and the list the fallback
    /// procedure offers. Variants that are usable here come first, ranked the way selection ranks
    /// them; the rest follow with the check they failed, in manifest order.
    #[must_use]
    pub fn alternatives(&self, request: &Request<'_>) -> Vec<RejectionRow> {
        let variants = request.manifest.all_variants();
        let needed = Self::required(request.operation);
        let mut viable: Vec<(String, Candidate)> = Vec::new();
        let mut refused: Vec<RejectionRow> = Vec::new();
        for variant in &variants {
            let Ok(candidate) = candidate_of(variant) else {
                continue;
            };
            if !is_known_backend(&candidate.backend) {
                refused.push(RejectionRow {
                    variant: variant.name.clone(),
                    check: "backend_availability".to_string(),
                    reason: format!("backend `{}` is not one Nexa can drive", candidate.backend),
                });
                continue;
            }
            let single = [candidate.clone()];
            let evaluation = evaluate(
                &single,
                &self.target,
                &self.facts,
                &needed,
                &Preferences::default(),
            );
            match evaluation.rejected.into_iter().next() {
                Some(rejected) => refused.push(RejectionRow {
                    variant: variant.name.clone(),
                    check: check_name(&rejected.rejection).to_string(),
                    reason: rejected.rejection.explain(),
                }),
                None => viable.push((variant.name.clone(), candidate)),
            }
        }
        let mut rows: Vec<RejectionRow> = ordered(
            viable
                .iter()
                .map(|(_, candidate)| candidate.clone())
                .collect(),
            &Preferences::default(),
        )
        .into_iter()
        .map(|candidate| RejectionRow {
            variant: candidate.name.clone(),
            check: "viable".to_string(),
            reason: format!("usable here: {} via {}", candidate.kind, candidate.backend),
        })
        .collect();
        rows.extend(refused);
        rows
    }
}

fn variant_of<'a>(variants: &'a [Variant], name: &str) -> Option<&'a Variant> {
    variants.iter().find(|variant| variant.name == name)
}

#[cfg(test)]
mod tests;
