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
    for entry in registry.entries() {
        priorities.push((entry.adapter.descriptor().id.as_str(), entry.priority));
    }
    for adapter in &usable {
        let descriptor = adapter.descriptor();
        if !adapter.supports(SourceCapability::Search) && !adapter.supports(SourceCapability::Info)
        {
            continue;
        }
        // A source that can search is asked to; one that can only answer about a specific package
        // is not, because guessing an identifier from a query is how a name becomes a package from
        // the wrong place.
        if !adapter.supports(SourceCapability::Search) {
            continue;
        }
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

    let report = build_report(&normalised, &resolution, &failed);

    if format.is_json() {
        return output::json(&report);
    }
    print_text(&report);
    Ok(())
}

/// Assemble the printable report from a resolution.
#[must_use]
fn build_report(query: &str, resolution: &Resolution, failed: &[FailedRow]) -> Report {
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
        explanation: resolution.explanation(),
    }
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
        output::line("no candidate can be installed on this machine");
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
