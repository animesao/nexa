//! `nexa resolve <query>` - rank the candidates several sources offer, and say why.
//!
//! This is the first command in Nexa that asks more than one source about one query and has to
//! choose. It **does not install anything**: it prints an order and a list of refusals. RFC-012 puts
//! planning and execution in `nexa-exec`, and nothing here can reach them.
//!
//! What it adds over `nexa source search`, which stays exactly as it was:
//!
//! * every source's candidates are converted to one model, with provenance copied and unknowns kept;
//! * compatibility is evaluated against *this* machine, field by field;
//! * trust policy is applied, and a refused candidate is reported rather than dropped;
//! * the surviving order is deterministic and the reason each one placed where it did is printable.
//!
//! `nexa search` and `nexa source search` are untouched: this is a new command, not a change to an
//! existing one, and the tests assert the old behaviours still hold.
//!
//! # Every source is accounted for
//!
//! A report says what happened to *each* selected source, and the four outcomes are kept apart
//! because a user acts differently on each of them:
//!
//! | Outcome | Where it appears |
//! |---|---|
//! | asked, answered, nothing matched | nowhere - `accepted` and `rejected` are empty and that is a result |
//! | asked, failed | `failed_sources` |
//! | not asked: does not support `search` | `skipped_sources`, with the missing capability |
//! | not selected by `--source` | nowhere, because it was never part of the question |
//!
//! Before `skipped_sources` existed, the third case produced the same empty report as the first:
//! `nexa resolve firefox --source github` exited 0 having asked nothing, which reads as "the package
//! does not exist". Now it says which capability is missing and fails, because no search happened.
//! A source that *can* search and merely found nothing still succeeds - the two are not the same
//! event and must not be reported as if they were.

use anyhow::Result;
use nexa_source::{
    MachineContext, MetadataOrigin, PackageType, Policy, Ranked, Rejected, Resolution, SearchQuery,
    SourceCapability, UnifiedCandidate, rank,
};
use serde::Serialize;

use crate::config::Config;
use crate::output::{self, Format};
use crate::sources;

/// How many candidates to ask each source for.
const PER_SOURCE_LIMIT: usize = 20;

/// The sources this build can construct, in the order `source list` prints them.
///
/// Named so a `--source` typo is a refusal rather than a silently empty result.
pub const KNOWN_SOURCES: &[&str] = &["nixpkgs", "aur", "github"];

/// Turn a `--source` filter into the selection `sources::build` understands.
///
/// An empty filter means every source, which is the documented default of this command. A filter
/// that names one source asks only that one, which is what a caller wanting a deterministic
/// answer - including a test - needs.
#[must_use]
fn selection_for(only: &[String]) -> sources::Selection {
    if only.is_empty() {
        return sources::default_selection();
    }
    sources::Selection {
        nixpkgs: only.iter().any(|id| id == "nixpkgs"),
        aur: only.iter().any(|id| id == "aur"),
        github: only.iter().any(|id| id == "github"),
    }
}

/// The machine, in the terms compatibility is decided in.
///
/// Detection happens once and is converted here, so the resolver never touches
/// `nexa_platform` and a test can hand it a machine that is not the one running.
#[must_use]
pub fn machine_context() -> MachineContext {
    let report = crate::platform_report();
    let platform = &report.platform;
    MachineContext {
        architecture: Some(platform.architecture.machine.as_str().to_string()),
        // `std::env::consts::OS` is what the binary was built for, which is the honest answer to
        // "what will run here". The detector does not report an OS name separately.
        operating_system: Some(std::env::consts::OS.to_string()),
        distribution: platform.distribution.id.clone(),
        distribution_family: Some(platform.distribution.family.as_str().to_string()),
        libc: if platform.libc.family == nexa_platform::LibcFamily::Unknown {
            None
        } else {
            Some(platform.libc.family.as_str().to_string())
        },
        libc_version: platform.libc.version.clone(),
        managers: platform
            .managers
            .iter()
            .filter(|manager| manager.available())
            .map(|manager| manager.backend.as_str().to_string())
            .collect(),
    }
}

/// One accepted candidate, as printed and as JSON.
#[derive(Debug, Clone, Serialize)]
pub struct AcceptedRow {
    /// Rank, starting at 1.
    pub rank: usize,
    /// `nixpkgs:firefox@128.0`.
    pub identity: String,
    /// Source id.
    pub source: String,
    /// Version as stated.
    pub version: String,
    /// Package type, which is also the mechanism an install would use.
    pub package_type: &'static str,
    /// Trust level.
    pub trust: &'static str,
    /// Compatibility verdict.
    pub compatibility: &'static str,
    /// One line of what was confirmed or what is missing.
    pub compatibility_detail: String,
    /// Whether installing would need a flag.
    pub requires_consent: bool,
    /// Metadata fields nobody supplied.
    pub unknown_metadata: Vec<&'static str>,
    /// The ranking keys, so the order can be explained rather than asserted.
    pub score: ScoreRow,
}

/// The ranking key, flattened for display.
#[derive(Debug, Clone, Serialize)]
pub struct ScoreRow {
    /// 0 when the user named this source.
    pub source_preference: u8,
    /// Lower is better.
    pub compatibility: u8,
    /// Lower is better.
    pub trust: u8,
    /// Lower is better.
    pub package_type: u8,
    /// Configured priority, or `null` when the source has none.
    pub source_priority: Option<u32>,
    /// More known fields is better.
    pub metadata_known: usize,
}

/// One refused candidate, as printed and as JSON.
#[derive(Debug, Clone, Serialize)]
pub struct RejectedRow {
    /// Identity.
    pub id: String,
    /// Source id.
    pub source: String,
    /// The machine-readable reason.
    pub reason: &'static str,
    /// The sentence a user reads.
    pub detail: String,
    /// Whether a flag or a different request could change the outcome.
    pub actionable: bool,
}

/// The whole command result.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// The query as normalised.
    pub query: String,
    /// The machine the ranking used.
    pub machine: MachineContext,
    /// Candidates that survived, best first.
    pub accepted: Vec<AcceptedRow>,
    /// Candidates that did not, with reasons.
    pub rejected: Vec<RejectedRow>,
    /// Names offered by more than one source, which a user should not install twice.
    pub conflicts: Vec<ConflictRow>,
    /// Sources asked that failed, so "no results" cannot hide "nothing was asked".
    pub failed_sources: Vec<FailedRow>,
    /// Sources that were enabled and selected but never asked, and why.
    ///
    /// This is a third outcome, not a sub-case of either neighbour. A source that failed *was*
    /// asked; a source that was skipped *was not*, and the reason is a property of the source
    /// rather than of the query. Collapsing it into `failed_sources` would make "this source cannot
    /// search" look like "this source is broken", and dropping it - which is what happened before -
    /// makes a `--source github` run look like a successful search that found nothing.
    ///
    /// Added rather than replacing anything: every field that existed before still exists with the
    /// same meaning.
    pub skipped_sources: Vec<SkippedRow>,
    /// The one-line explanation for the winner.
    pub explanation: String,
}

/// A name shared by several candidates.
#[derive(Debug, Clone, Serialize)]
pub struct ConflictRow {
    /// The shared name.
    pub name: String,
    /// The identities that share it.
    pub candidates: Vec<String>,
}

/// A source that could not answer.
#[derive(Debug, Clone, Serialize)]
pub struct FailedRow {
    /// Source id.
    pub source: String,
    /// Why.
    pub reason: String,
}

/// A source that was selected but never asked.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SkippedRow {
    /// Source id.
    pub source: String,
    /// A stable, machine-readable cause. `unsupported-capability` is the only one so far.
    pub reason: &'static str,
    /// The capability that was missing, when that is the cause (`search`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capability: Option<&'static str>,
    /// The sentence a user reads.
    pub detail: String,
}

/// The options `nexa resolve` accepts.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Sources the user named, which sort first.
    pub prefer: Vec<String>,
    /// Ask only these source ids. Empty means every enabled source.
    pub only: Vec<String>,
    /// Whether unknown compatibility may be offered with the doubt recorded.
    pub allow_unknown: bool,
    /// Whether untrusted sources may be offered without a flag.
    pub allow_untrusted: bool,
}

/// Run the command.
///
/// # Errors
/// Only failures of the command itself: a registry that cannot be built, a malformed source
/// selection. A source failing is *data*, reported in `failed_sources`, not an error - otherwise
/// one unreachable source would hide every answer the others gave.
pub async fn run(config: &Config, query: &str, options: &Options, format: Format) -> Result<()> {
    let normalised = nexa_source::resolve::normalise_query(query);
    // A `--source` that names nothing is a refusal, not an empty result: the user asked for one
    // source and would otherwise get a confident "nothing found" from having asked none.
    for named in &options.only {
        if !KNOWN_SOURCES.contains(&named.as_str()) {
            anyhow::bail!(
                "`{named}` is not a source this build can ask; use {}",
                KNOWN_SOURCES.join(", ")
            );
        }
    }
    let selection = selection_for(&options.only);
    let registry = sources::build(config, &selection)?;
    let (usable, unusable) = registry.usable();

    let mut failed = Vec::new();
    for (id, error) in &unusable {
        failed.push(FailedRow {
            source: id.clone(),
            reason: error.to_string(),
        });
    }

    // Ask every usable source, in the registry's fixed priority order, and convert in the same
    // order. The conversion order therefore does not depend on which source answered first, which
    // is what keeps the *input* to a deterministic ranking deterministic too.
    let mut candidates: Vec<UnifiedCandidate> = Vec::new();
    let mut priorities: Vec<(&str, u32)> = Vec::new();
    let mut skipped: Vec<SkippedRow> = Vec::new();
    let mut asked = 0_usize;
    for entry in registry.entries() {
        priorities.push((entry.adapter.descriptor().id.as_str(), entry.priority));
    }
    for adapter in &usable {
        let descriptor = adapter.descriptor();
        // A source that cannot search is **not** silently dropped. Two different situations used to
        // leave the same empty output:
        //
        //   * a source that answered and had nothing to offer, and
        //   * a source that was never asked, because searching is not something it can do.
        //
        // The second is a property of the source, not of the query, and saying so is the whole
        // point of `skipped_sources`. `info` is not a substitute: it answers about one identifier
        // the user must already know, and guessing one from a free-text query is how a name becomes
        // a package from the wrong place.
        if !adapter.supports(SourceCapability::Search) {
            // What it can do is stated with the same vocabulary as everything else here, and it
            // is only claimed when the capability is really there.
            let can_instead: Vec<&str> = [
                SourceCapability::Info,
                SourceCapability::Resolve,
                SourceCapability::Download,
            ]
            .into_iter()
            .filter(|capability| adapter.supports(*capability))
            .map(SourceCapability::as_str)
            .collect();
            let detail = if can_instead.is_empty() {
                format!(
                    "`{}` does not support search and offers nothing that can answer a query \
                     instead",
                    descriptor.id
                )
            } else {
                format!(
                    "`{}` does not support search; it can {} - but not answer a query",
                    descriptor.id,
                    can_instead.join(", ")
                )
            };
            skipped.push(SkippedRow {
                source: descriptor.id.clone(),
                reason: "unsupported-capability",
                capability: Some(SourceCapability::Search.as_str()),
                detail,
            });
            continue;
        }
        asked += 1;
        match adapter
            .search(SearchQuery {
                text: query,
                limit: PER_SOURCE_LIMIT,
            })
            .await
        {
            Ok(page) => {
                let origin = MetadataOrigin::SourceApi;
                for candidate in page.candidates {
                    candidates.push(UnifiedCandidate::from_source(
                        &candidate,
                        descriptor.kind,
                        origin,
                    ));
                }
            }
            Err(error) => failed.push(FailedRow {
                source: descriptor.id.clone(),
                reason: error.to_string(),
            }),
        }
    }

    let policy = Policy {
        require_trust: if options.allow_untrusted {
            nexa_source::TrustLevel::Untrusted
        } else {
            Policy::trust_floor()
        },
        preferred_sources: options.prefer.clone(),
        allow_unknown_compatibility: options.allow_unknown,
        allow_unknown_type: false,
    };

    let mut resolution = rank(candidates, &machine_context(), &policy, &priorities);
    resolution.source_errors = failed
        .iter()
        .map(|row| nexa_source::SourceFailure {
            source_id: row.source.clone(),
            detail: row.reason.clone(),
            transient: false,
        })
        .collect();

    let report = build_report(&normalised, &resolution, &failed, &skipped);

    if format.is_json() {
        output::json(&report)?;
    } else {
        print_text(&report);
    }

    // A run in which no source was asked is not a search that found nothing, and must not exit like
    // one. This only triggers when the user was explicit: either they named a source that cannot
    // search, or every source they named could not be asked. With no `--source` the AUR and Nixpkgs
    // are always askable, so the general case is unaffected - and when several sources were named,
    // one skipped source does not discard the others' answers.
    if asked == 0 {
        if options.only.is_empty() {
            anyhow::bail!(
                "no source could be asked about `{normalised}`: {}",
                describe_why_nothing_was_asked(&failed, &skipped)
            );
        }
        anyhow::bail!(
            "no source you named can search: {}",
            describe_why_nothing_was_asked(&failed, &skipped)
        );
    }
    Ok(())
}

/// One sentence naming every reason nothing was asked.
///
/// Used only on the `asked == 0` path, where the user needs both halves at once: a source that
/// cannot search and a source that failed are different problems with different fixes.
fn describe_why_nothing_was_asked(failed: &[FailedRow], skipped: &[SkippedRow]) -> String {
    let mut parts: Vec<String> = skipped
        .iter()
        .map(|row| format!("{}: {}", row.source, row.detail))
        .collect();
    parts.extend(
        failed
            .iter()
            .map(|row| format!("{}: could not be asked ({})", row.source, row.reason)),
    );
    if parts.is_empty() {
        return "no source was selected".to_string();
    }
    parts.join("; ")
}

/// Assemble the printable report from a resolution.
#[must_use]
fn build_report(
    query: &str,
    resolution: &Resolution,
    failed: &[FailedRow],
    skipped: &[SkippedRow],
) -> Report {
    let accepted: Vec<AcceptedRow> = resolution
        .accepted
        .iter()
        .enumerate()
        .map(|(index, ranked)| accepted_row(index + 1, ranked))
        .collect();
    let rejected: Vec<RejectedRow> = resolution.rejected.iter().map(rejected_row).collect();
    let conflicts = nexa_source::resolve::conflict_groups(&resolution.accepted)
        .into_iter()
        .map(|(name, candidates)| ConflictRow { name, candidates })
        .collect();
    Report {
        query: query.to_string(),
        machine: resolution.machine.clone(),
        accepted,
        rejected,
        conflicts,
        failed_sources: failed.to_vec(),
        skipped_sources: skipped.to_vec(),
        explanation: explanation_for(resolution, failed, skipped),
    }
}

/// The one-line conclusion, which has to describe what actually happened.
///
/// `Resolution::explanation` only knows about candidates and refusals, so it answers "no source
/// returned a candidate" - true but useless when the reason is that no source was asked. Only that
/// case is overridden; every other sentence is the resolver's own.
fn explanation_for(resolution: &Resolution, failed: &[FailedRow], skipped: &[SkippedRow]) -> String {
    if resolution.accepted.is_empty()
        && resolution.rejected.is_empty()
        && failed.is_empty()
        && !skipped.is_empty()
    {
        let names: Vec<String> = skipped.iter().map(|row| format!("`{}`", row.source)).collect();
        return format!(
            "not searched: {} cannot answer a query",
            names.join(", ")
        );
    }
    resolution.explanation()
}

fn accepted_row(rank: usize, ranked: &Ranked) -> AcceptedRow {
    let candidate = &ranked.candidate;
    AcceptedRow {
        rank,
        identity: candidate.install_identity(),
        source: candidate.provenance.source_id.clone(),
        version: candidate.version.clone(),
        package_type: candidate.package_type.as_str(),
        trust: candidate.provenance.trust.as_str(),
        compatibility: ranked.compatibility.verdict.as_str(),
        compatibility_detail: ranked.compatibility.summary(),
        requires_consent: candidate.requires_consent(),
        unknown_metadata: candidate.metadata.unknown_fields(),
        score: ScoreRow {
            source_preference: ranked.score.source_preference,
            compatibility: ranked.score.compatibility,
            trust: ranked.score.trust,
            package_type: ranked.score.package_type,
            source_priority: if ranked.score.source_priority == u32::MAX {
                None
            } else {
                Some(ranked.score.source_priority)
            },
            metadata_known: candidate.metadata.known_field_count(),
        },
    }
}

fn rejected_row(rejected: &Rejected) -> RejectedRow {
    RejectedRow {
        id: rejected.id.clone(),
        source: rejected.source_id.clone(),
        reason: rejected.reason.code(),
        detail: rejected.reason.to_string(),
        actionable: rejected.reason.is_actionable(),
    }
}

/// Print the report as text.
///
/// Everything uncertain is spelled out: `unknown` is never omitted from a column, because a blank
/// cell reads as "fine".
fn print_text(report: &Report) {
    let machine = &report.machine;
    output::line(format!(
        "resolving `{}` for {} · {} · {}{}",
        report.query,
        machine.architecture.as_deref().unwrap_or("unknown arch"),
        machine.operating_system.as_deref().unwrap_or("unknown os"),
        machine.libc.as_deref().unwrap_or("unknown libc"),
        machine
            .libc_version
            .as_deref()
            .map_or_else(String::new, |version| format!(" {version}"))
    ));

    if report.accepted.is_empty() {
        // "Nothing found" and "nothing was asked" are different sentences. A user who ran
        // `--source github` and read "no candidate can be installed" would conclude the package
        // does not exist, when in fact no search happened.
        if report.failed_sources.is_empty() && !report.skipped_sources.is_empty() {
            output::line(format!(
                "not searched: {}",
                report
                    .skipped_sources
                    .iter()
                    .map(|row| format!("`{}` cannot search", row.source))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        } else {
            output::line("no candidate can be installed on this machine");
        }
    } else {
        output::line("");
        output::line(
            "rank  identity                              type          trust      compatibility",
        );
        for row in &report.accepted {
            output::line(format!(
                "{:<5} {:<37} {:<13} {:<10} {}",
                row.rank, row.identity, row.package_type, row.trust, row.compatibility
            ));
            if row.compatibility != "compatible" {
                output::note(format!("{}: {}", row.identity, row.compatibility_detail));
            }
            if row.requires_consent {
                output::note(format!(
                    "{}: needs `--allow-untrusted` ({})",
                    row.identity, row.trust
                ));
            }
            if !row.unknown_metadata.is_empty() {
                output::note(format!(
                    "{}: source stated no {}",
                    row.identity,
                    row.unknown_metadata.join(", ")
                ));
            }
        }
    }

    if !report.rejected.is_empty() {
        output::line("");
        output::line("refused:");
        for row in &report.rejected {
            let marker = if row.actionable { "" } else { " (final)" };
            output::line(format!(
                "  {:<37} {:<22} {}{marker}",
                row.id, row.reason, row.detail
            ));
        }
    }

    if !report.conflicts.is_empty() {
        output::line("");
        output::line("shared names (different packages - installing more than one may conflict):");
        for conflict in &report.conflicts {
            output::line(format!(
                "  {}: {}",
                conflict.name,
                conflict.candidates.join(", ")
            ));
        }
    }

    if !report.failed_sources.is_empty() {
        output::line("");
        for failure in &report.failed_sources {
            output::note(format!("{}: {}", failure.source, failure.reason));
        }
    }

    // Skipped sources are reported separately from failed ones, because the sentence a user needs
    // is different: one says "this broke", the other says "this was never asked, and here is why".
    if !report.skipped_sources.is_empty() {
        output::line("");
        output::line("skipped:");
        for row in &report.skipped_sources {
            let capability = row
                .capability
                .map_or_else(String::new, |name| format!(" ({name})"));
            output::line(format!(
                "  {:<12} {}{capability}",
                row.source, row.reason
            ));
            output::note(&row.detail);
        }
    }

    output::line("");
    output::line(format!("chosen: {}", report.explanation));
}

/// The package types this command can offer: every type that names a mechanism.
///
/// A list rather than prose so a test can assert the set directly. None of these implies that this
/// command installs anything - it only says which mechanisms an install *would* use.
pub const SUPPORTED_TYPES: &[PackageType] = &[
    PackageType::Nix,
    PackageType::Native,
    PackageType::SourceBuild,
    PackageType::Artifact,
    PackageType::Catalogue,
];
