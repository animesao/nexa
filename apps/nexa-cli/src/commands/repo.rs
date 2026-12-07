//! `nexa repo list|add|remove`.
//!
//! Repository records live in the state store, which is a cache of the user's intent: the
//! source of truth for *this* release is `paths.registry` in the configuration file. `repo add`
//! therefore records the repository and tells the user what to put in their configuration
//! instead of rewriting it behind their back.

use anyhow::{Result, bail};
use serde::Serialize;

use crate::context::Context;
use crate::output::{self, Format};

/// One registered repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    /// Repository id.
    pub id: String,
    /// Base URL.
    pub url: String,
    /// Kind (`official`, `community`, `local`).
    pub kind: String,
    /// Enabled channels.
    pub channels: Vec<String>,
    /// Trusted key ids.
    pub trusted_keyids: Vec<String>,
    /// Whether it is enabled.
    pub enabled: bool,
    /// Last successful sync, RFC 3339.
    pub last_synced_at: Option<String>,
}

/// `repo list`.
///
/// # Errors
/// State store failures.
pub fn list(ctx: &Context, format: Format) -> Result<()> {
    let rows: Vec<Row> = ctx
        .state()
        .repositories()?
        .into_iter()
        .map(|record| Row {
            id: record.id,
            url: record.url,
            kind: record.kind,
            channels: record.channels,
            trusted_keyids: record.trusted_keyids,
            enabled: record.enabled,
            last_synced_at: record.last_synced_at.map(|time| time.to_rfc3339()),
        })
        .collect();

    if format.is_json() {
        return output::json(&rows);
    }
    if rows.is_empty() {
        output::note("no repositories registered");
        if let Some(root) = ctx.registry_root() {
            output::note(format!("the active package source is {}", root.display()));
        }
        return Ok(());
    }
    for row in &rows {
        output::line(format!(
            "{}  {}  [{}]  {}",
            row.id,
            row.url,
            row.channels.join(", "),
            row.kind
        ));
    }
    Ok(())
}

/// `repo add`.
///
/// # Errors
/// Invalid id, URL or channel; state failures.
pub fn add(
    ctx: &Context,
    id: &str,
    url: &str,
    kind: &str,
    channels: &[String],
    keyids: &[String],
    format: Format,
) -> Result<()> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        bail!("repository id must be non-empty and contain only a-z, 0-9 and '-'");
    }
    let parsed = url
        .parse::<url::Url>()
        .map_err(|error| anyhow::anyhow!("`{url}` is not a URL: {error}"))?;
    if parsed.scheme() != "https" && parsed.scheme() != "file" {
        bail!("repository URLs must be https (or file for a local mirror)");
    }
    let kind = match kind {
        "official" | "community" | "local" => kind.to_string(),
        other => bail!("unknown repository kind `{other}`; use official, community or local"),
    };
    let channels: Vec<String> = if channels.is_empty() {
        vec!["stable".to_string()]
    } else {
        channels.to_vec()
    };
    for channel in &channels {
        if nexa_manifest::Channel::parse(channel).is_none() {
            bail!("unknown channel `{channel}`; use stable, testing or edge");
        }
    }

    let record = nexa_state::RepositoryRecord {
        id: id.to_string(),
        url: url.to_string(),
        kind,
        channels,
        trusted_keyids: keyids.to_vec(),
        enabled: true,
        added_at: chrono_now(),
        last_synced_at: None,
    };
    ctx.state().upsert_repository(&record)?;

    if format.is_json() {
        return output::json(&serde_json::json!({ "id": id, "registered": true }));
    }
    output::line(format!("registered repository `{id}`"));
    if ctx.registry_root().is_none() {
        output::note(format!(
            "this release reads packages from `paths.registry` in {}; a remote repository is \
             used by `nexa sync` once it lands",
            ctx.paths().config_file.display()
        ));
    }
    Ok(())
}

/// `repo remove`.
///
/// # Errors
/// When the repository is not registered, or state failures.
pub fn remove(ctx: &Context, id: &str, format: Format) -> Result<()> {
    ctx.state().remove_repository(id)?;
    if format.is_json() {
        return output::json(&serde_json::json!({ "id": id, "registered": false }));
    }
    output::line(format!("removed repository `{id}`"));
    Ok(())
}

fn chrono_now() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now()
}
