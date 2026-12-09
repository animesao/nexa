//! `nexa source list|info|search`.
//!
//! These report the source layer as it is **configured**, which is the only thing that can be
//! answered without doing I/O. Four questions get confused with each other and are kept apart here:
//!
//! | Question | Answered here? | By what |
//! |---|---|---|
//! | configured? | **yes** | `Adapter::available()`, which every adapter answers from configuration alone |
//! | reachable right now? | **no** | nothing yet; a command that tries and fails reports it |
//! | searchable? | yes | the claimed `search`/`info` capabilities |
//! | permitted? | yes | `enabled` plus the trust level that decides consent |
//!
//! `nexa source list` used to print `available` for the first of those, which overstated it: a
//! machine with no network and no `nix` binary listed every source as available, because
//! `available()` answers "is this configured" and must stay cheap and synchronous. The column and
//! the JSON field are now called `configured`, and no output claims a source was reached.

use std::fmt::Write as _;

use anyhow::Result;
use nexa_source::{SearchQuery, SourceCapability};
use serde::Serialize;

use crate::config::Config;
use crate::output::{self, Format};
use crate::sources;

/// One row of `nexa source list`.
#[derive(Debug, Clone, Serialize)]
pub struct Listing {
    /// Stable source id.
    pub id: String,
    /// Human name.
    pub name: String,
    /// What kind of source it is.
    pub kind: &'static str,
    /// How it is reached.
    pub transport: &'static str,
    /// Trust level, which changes whether an install needs a flag.
    pub trust: &'static str,
    /// Whether an install from it needs explicit consent.
    pub requires_consent: bool,
    /// Whether the user has it enabled.
    pub enabled: bool,
    /// Whether it is configured on this machine.
    ///
    /// This is `Adapter::available()`, which is synchronous and does no I/O, so it cannot know
    /// whether the source is reachable: all four adapters answer from configuration alone. It is
    /// **not** a statement that the source answered, that it can be searched, or that the user may
    /// install from it. Renamed from `available` for exactly that reason.
    pub configured: bool,
    /// Why it is not configured, when the adapter can say.
    pub reason: Option<String>,
    /// What it can do.
    pub capabilities: Vec<&'static str>,
    /// Its position in the priority order.
    pub priority: u32,
}

/// `nexa source list`.
///
/// # Errors
/// Configuration or serialisation failures.
pub fn list(config: &Config, format: Format) -> Result<()> {
    let registry = sources::build(config, &sources::default_selection())?;
    let rows: Vec<Listing> = registry
        .entries()
        .iter()
        .map(|entry| {
            let adapter = entry.adapter.as_ref();
            let descriptor = adapter.descriptor();
            let configuration = adapter.available();
            Listing {
                id: descriptor.id.clone(),
                name: descriptor.name.clone(),
                kind: descriptor.kind.as_str(),
                transport: descriptor.transport.as_str(),
                trust: descriptor.trust.as_str(),
                requires_consent: descriptor.trust.requires_consent(),
                enabled: descriptor.enabled,
                configured: configuration.is_ok(),
                reason: configuration.err().map(|error| error.to_string()),
                capabilities: descriptor
                    .capabilities
                    .iter()
                    .map(SourceCapability::as_str)
                    .collect(),
                priority: entry.priority,
            }
        })
        .collect();
    if format.is_json() {
        return output::json(&rows);
    }
    output::line("source     kind      trust      configured capabilities");
    for listing in &rows {
        output::line(format!(
            "{:<10} {:<9} {:<10} {:<10} {}",
            listing.id,
            listing.kind,
            listing.trust,
            if listing.configured { "yes" } else { "no" },
            if listing.capabilities.is_empty() {
                "none".to_string()
            } else {
                listing.capabilities.join(",")
            }
        ));
        if let Some(reason) = &listing.reason {
            output::note(format!("{}: {reason}", listing.id));
        }
        if listing.requires_consent {
            output::note(format!(
                "{}: installing from it needs --allow-untrusted",
                listing.id
            ));
        }
    }
    // The consent rule is the point of the trust column, so it is stated once rather than assumed.
    output::note(
        "a source whose trust is `unsigned` or `untrusted` cannot be installed from without \
         --allow-untrusted",
    );
    // "configured" is not "reachable", and saying so costs one line.
    output::note(
        "`configured` means the source is set up on this machine; it does not mean it was \
         reached. `nexa resolve` asks the sources and reports any that fail",
    );
    Ok(())
}

/// `nexa source info <id>`.
///
/// # Errors
/// An unknown source id, or serialisation.
pub fn info(config: &Config, id: &str, format: Format) -> Result<()> {
    let registry = sources::build(config, &sources::default_selection())?;
    let adapter = registry.get(id).ok_or_else(|| {
        let known: Vec<&str> = registry
            .entries()
            .iter()
            .map(|entry| entry.adapter.descriptor().id.as_str())
            .collect();
        anyhow::anyhow!(
            "unknown source `{id}`; known sources: {}",
            if known.is_empty() {
                "none".to_string()
            } else {
                known.join(", ")
            }
        )
    })?;
    let descriptor = adapter.descriptor();
    let mut text = String::new();
    let _ = writeln!(text, "id:           {}", descriptor.id);
    let _ = writeln!(text, "name:         {}", descriptor.name);
    let _ = writeln!(text, "kind:         {}", descriptor.kind.as_str());
    let _ = writeln!(text, "transport:    {}", descriptor.transport.as_str());
    let _ = writeln!(text, "trust:        {}", descriptor.trust.as_str());
    let _ = writeln!(
        text,
        "consent:      {}",
        if descriptor.trust.requires_consent() {
            "required (--allow-untrusted)"
        } else {
            "not required"
        }
    );
    let _ = writeln!(text, "capabilities:");
    for capability in descriptor.capabilities.iter() {
        let _ = writeln!(
            text,
            "  {:<24} {}",
            capability.as_str(),
            capability.description()
        );
    }
    // Stating the absences is the honest half: a capability the source does not claim returns
    // `unsupported`, and a user reading this should know before they try.
    let missing: Vec<&str> = SourceCapability::ALL
        .iter()
        .filter(|capability| !descriptor.capabilities.has(**capability))
        .map(|capability| capability.as_str())
        .collect();
    if !missing.is_empty() {
        let _ = writeln!(text, "not supported: {}", missing.join(", "));
    }
    // Named `configured` for the same reason as the column: this is a configuration answer, not a
    // statement about reachability.
    if let Err(error) = adapter.available() {
        let _ = writeln!(text, "not configured: {error}");
    }
    if format.is_json() {
        return output::json(&serde_json::json!({
            "id": descriptor.id,
            "name": descriptor.name,
            "kind": descriptor.kind.as_str(),
            "transport": descriptor.transport.as_str(),
            "trust": descriptor.trust.as_str(),
            "requires_consent": descriptor.trust.requires_consent(),
            "capabilities": descriptor.capabilities.iter().map(SourceCapability::as_str).collect::<Vec<_>>(),
            "unsupported": missing,
        }));
    }
    output::line(text.trim_end());
    Ok(())
}

/// One candidate, as printed by `nexa source search`.
#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    /// `<source>:<name>`.
    pub id: String,
    /// Version.
    pub version: String,
    /// Summary.
    pub summary: String,
    /// Trust level of the source that offered it.
    pub trust: &'static str,
    /// The source that offered it.
    pub source: String,
    /// Anything the user should read before choosing it.
    pub warnings: Vec<String>,
}

/// `nexa source search <query>`.
///
/// Runs the query against every source that claims search, and reports each source's outcome
/// separately. A source that failed does not silence the others, and does not look like "no
/// results": that distinction is the reason this command exists rather than folding everything into
/// `nexa search`.
///
/// Async because it awaits each source: the dispatcher already runs on a runtime, and blocking on
/// one from inside it panics with "cannot block the current thread from within a runtime".
///
/// # Errors
/// Serialisation failures. A source failure is reported, not raised.
pub async fn search(config: &Config, query: &str, format: Format) -> Result<()> {
    let registry = sources::build(config, &sources::default_selection())?;
    let (usable, unusable) = registry.usable();
    let mut hits: Vec<Hit> = Vec::new();
    let mut failures: Vec<(String, String)> = Vec::new();
    for (id, error) in &unusable {
        failures.push((id.clone(), error.to_string()));
    }
    for adapter in &usable {
        if !adapter.supports(SourceCapability::Search) {
            continue;
        }
        let page = adapter
            .search(SearchQuery {
                text: query,
                limit: 20,
            })
            .await;
        match page {
            Ok(page) => {
                for candidate in page.candidates {
                    hits.push(Hit {
                        id: candidate.id.to_string(),
                        version: candidate.version,
                        summary: candidate.summary,
                        trust: candidate.trust.as_str(),
                        source: candidate.source_id,
                        warnings: candidate.warnings,
                    });
                }
            }
            Err(error) => failures.push((adapter.descriptor().id.clone(), error.to_string())),
        }
    }
    // Official first, then by id: a nixpkgs hit should not be buried under an AUR one.
    hits.sort_by(|a, b| a.trust.cmp(b.trust).then_with(|| a.id.cmp(&b.id)));
    if format.is_json() {
        return output::json(&serde_json::json!({
            "query": query,
            "hits": hits,
            "failed_sources": failures
                .iter()
                .map(|(id, reason)| serde_json::json!({"source": id, "reason": reason}))
                .collect::<Vec<_>>(),
        }));
    }
    if hits.is_empty() {
        output::line(format!("no package matched `{query}`"));
    } else {
        output::line("id                                 version            trust      source");
        for hit in &hits {
            output::line(format!(
                "{:<34} {:<18} {:<10} {}",
                hit.id, hit.version, hit.trust, hit.source
            ));
            if !hit.summary.is_empty() {
                output::note(&hit.summary);
            }
            for warning in &hit.warnings {
                output::note(format!("{}: {warning}", hit.id));
            }
        }
    }
    // Silent failure would be the worst outcome: a user seeing no results must know whether a
    // source was even reachable.
    for (id, reason) in &failures {
        output::note(format!("{id}: {reason}"));
    }
    Ok(())
}
