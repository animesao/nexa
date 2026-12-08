//! `nexa search <query>` - find packages in the configured registry.

use anyhow::Result;
use serde::Serialize;

use crate::context::Context;
use crate::output::{self, Format};

/// One search hit, as printed and as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hit {
    /// Package id.
    pub id: String,
    /// Version.
    pub version: String,
    /// Channel the hit came from.
    pub channel: String,
    /// Systems the build supports.
    pub systems: Vec<String>,
    /// One-line summary.
    pub summary: Option<String>,
}

/// Run the command.
///
/// # Errors
/// Missing registry, repository read failures.
pub fn run(ctx: &Context, query: &str, channel: Option<&str>, format: Format) -> Result<()> {
    let registry = ctx.registry()?;
    let channel = match channel {
        Some(raw) => Some(nexa_manifest::Channel::parse(raw).ok_or_else(|| {
            anyhow::anyhow!("unknown channel `{raw}`; use stable, testing or edge")
        })?),
        None => None,
    };
    let hits: Vec<Hit> = registry
        .search(query, channel)
        .into_iter()
        .map(|(channel, entry)| Hit {
            id: entry.id.clone(),
            version: entry.version.to_string(),
            channel: channel.to_string(),
            systems: entry.systems.clone(),
            summary: entry.summary.clone(),
        })
        .collect();

    if format.is_json() {
        return output::json(&hits);
    }
    if hits.is_empty() {
        output::note(format!(
            "no package matches `{query}` in {}",
            registry.descriptor().id
        ));
        return Ok(());
    }
    let width = hits
        .iter()
        .map(|hit| hit.id.len())
        .max()
        .unwrap_or(4)
        .min(40);
    for hit in &hits {
        output::line(format!(
            "{:<width$}  {:<10}  {}",
            hit.id,
            hit.version,
            hit.summary.as_deref().unwrap_or("")
        ));
    }
    Ok(())
}
