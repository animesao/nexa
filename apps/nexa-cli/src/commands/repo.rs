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
    /// Root key fingerprints the user pinned.
    pub root_fingerprints: Vec<String>,
    /// Whether the first root may be adopted without a pin.
    pub trust_on_first_use: bool,
    /// When the verified local copy was written, RFC 3339.
    pub metadata_synced_at: Option<String>,
    /// When the verified local copy expires, RFC 3339.
    pub metadata_expires: Option<String>,
    /// Whether the local copy has expired at the time of the call.
    pub metadata_expired: bool,
}

/// `repo list`.
///
/// # Errors
/// State store failures.
pub fn list(ctx: &Context, format: Format) -> Result<()> {
    let store = nexa_sync::Store::new(ctx.paths().cache_dir.clone());
    let now = chrono::Utc::now();
    let rows: Vec<Row> = ctx
        .state()
        .repositories()?
        .into_iter()
        .map(|record| {
            // A missing or unreadable copy is reported as "no metadata", never as an error: the
            // list is about registrations, and a broken copy is what `nexa sync` is for.
            let copy = store.current(&record.id).ok().flatten();
            Row {
                id: record.id,
                url: record.url,
                kind: record.kind,
                channels: record.channels,
                trusted_keyids: record.trusted_keyids,
                enabled: record.enabled,
                last_synced_at: record.last_synced_at.map(|time| time.to_rfc3339()),
                root_fingerprints: record.root_fingerprints,
                trust_on_first_use: record.trust_on_first_use,
                metadata_synced_at: copy
                    .as_ref()
                    .map(|copy| copy.record().synced_at.to_rfc3339()),
                metadata_expires: copy.as_ref().map(|copy| copy.record().expires.to_rfc3339()),
                metadata_expired: copy.as_ref().is_some_and(|copy| copy.is_expired(now)),
            }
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
        match &row.metadata_synced_at {
            None => output::note(format!(
                "{} has no verified local copy; run `nexa sync {}`",
                row.id, row.id
            )),
            Some(synced) if row.metadata_expired => output::note(format!(
                "{} metadata is EXPIRED (synced {synced}); run `nexa sync {}`",
                row.id, row.id
            )),
            Some(synced) => output::note(format!(
                "{} metadata synced {synced}, valid until {}",
                row.id,
                row.metadata_expires.as_deref().unwrap_or("-")
            )),
        }
        if !row.root_fingerprints.is_empty() {
            output::note(format!(
                "{} pinned root key(s): {}",
                row.id,
                row.root_fingerprints.join(", ")
            ));
        }
    }
    Ok(())
}

/// What `repo add` was asked to register, as parsed from the command line.
#[derive(Debug, Clone, Copy)]
pub struct Registration<'a> {
    /// Repository id.
    pub id: &'a str,
    /// Base URL.
    pub url: &'a str,
    /// Kind: `official`, `community` or `local`.
    pub kind: &'a str,
    /// Channels the repository serves.
    pub channels: &'a [String],
    /// Trusted root key ids.
    pub keyids: &'a [String],
    /// Pinned root key fingerprints.
    pub root_fingerprints: &'a [String],
    /// Whether the first root may be adopted without a pin.
    pub trust_on_first_use: bool,
}

/// `repo add`.
///
/// # Errors
/// Invalid id, URL, channel or fingerprint; state failures.
pub fn add(ctx: &Context, registration: &Registration<'_>, format: Format) -> Result<()> {
    let Registration {
        id,
        url,
        kind,
        channels,
        keyids,
        root_fingerprints,
        trust_on_first_use,
    } = *registration;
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

    for fingerprint in root_fingerprints {
        if fingerprint.len() != 64 || !fingerprint.chars().all(|c| c.is_ascii_hexdigit()) {
            bail!(
                "`{fingerprint}` is not a root key fingerprint; fingerprints are 64 hex characters, \
                 as printed by the repository's operators"
            );
        }
    }
    if root_fingerprints.is_empty() && !trust_on_first_use {
        // Not an error: registering a repository you cannot sync yet is legitimate (you may be
        // pinning the fingerprint afterwards). Saying so now is cheaper than a confusing failure
        // at the first `nexa sync`.
        output::note(format!(
            "no --root-key given: `nexa sync {id}` will print the fingerprint the server presents \
             and refuse until you pin it with `nexa repo add {id} <url> --root-key <fingerprint>` \
             (or accept the risk with --trust-on-first-use)"
        ));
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
        root_fingerprints: root_fingerprints
            .iter()
            .map(|fingerprint| fingerprint.to_ascii_lowercase())
            .collect(),
        trust_on_first_use,
    };
    ctx.state().upsert_repository(&record)?;

    if format.is_json() {
        return output::json(&serde_json::json!({
            "id": id,
            "registered": true,
            "root_fingerprints": root_fingerprints,
            "trust_on_first_use": trust_on_first_use,
        }));
    }
    output::line(format!("registered repository `{id}`"));
    output::note(format!(
        "next: `nexa sync {id}` verifies the repository and writes the local copy that `search`, \
         `info` and `install` read"
    ));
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
