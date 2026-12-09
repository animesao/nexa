//! `nexa sync` - fetch, verify and install repository metadata.
//!
//! This is the only command that talks to a repository over the network. `search`, `info` and
//! `install` read the verified local copy this command produces, so they never need a network and
//! never see unverified metadata.

use anyhow::{Context as _, Result, bail};
use chrono::Utc;
use serde::Serialize;

use nexa_sync::{Store, SyncOutcome, SyncRequest, offline, sync_all};

use crate::context::Context;
use crate::output::{self, Format};

/// One repository's result, as printed and as JSON.
#[derive(Debug, Clone, Serialize)]
pub struct Row {
    /// Repository id.
    pub id: String,
    /// Whether the local copy changed in this run.
    pub changed: bool,
    /// Whether a new root of trust was adopted.
    pub root_rotated: bool,
    /// Fingerprint of the root of trust now in effect.
    pub root_fingerprint: String,
    /// Metadata versions.
    pub root_version: Option<u64>,
    /// Timestamp metadata version.
    pub timestamp_version: Option<u64>,
    /// Snapshot metadata version.
    pub snapshot_version: Option<u64>,
    /// Targets metadata version.
    pub targets_version: Option<u64>,
    /// When the copy was written.
    pub synced_at: Option<String>,
    /// When the metadata stops being valid.
    pub expires: Option<String>,
    /// Channels in the copy.
    pub channels: Vec<String>,
    /// Files in the copy.
    pub files: usize,
    /// Bytes in the copy.
    pub bytes: u64,
}

fn row_of(outcome: &SyncOutcome) -> Row {
    Row {
        id: outcome.id.clone(),
        changed: outcome.changed,
        root_rotated: outcome.root_rotated,
        root_fingerprint: outcome.root_fingerprint.clone(),
        root_version: outcome.versions.root,
        timestamp_version: outcome.versions.timestamp,
        snapshot_version: outcome.versions.snapshot,
        targets_version: outcome.versions.targets,
        synced_at: Some(outcome.synced_at.to_rfc3339()),
        expires: Some(outcome.expires.to_rfc3339()),
        channels: outcome.channels.iter().map(ToString::to_string).collect(),
        files: outcome.files,
        bytes: outcome.bytes,
    }
}

/// Which repositories to sync, and how.
#[derive(Debug, Clone, Copy)]
pub struct Selection<'a> {
    /// Repository ids named on the command line; empty means "everything enabled".
    pub only: &'a [String],
    /// Explicitly ask for every enabled repository.
    pub all: bool,
    /// Re-fetch even when the local copy is fresh.
    pub refresh: bool,
    /// Report the local copy without using the network.
    pub offline: bool,
    /// Read an expired local copy instead of refusing it.
    pub allow_expired: bool,
}

/// `nexa sync`.
///
/// # Errors
/// Unknown repository ids, no registered repositories, trust refusals, verification failures and
/// I/O problems. A failure leaves the previous verified copy in place.
pub async fn run(ctx: &Context, selection: &Selection<'_>, format: Format) -> Result<()> {
    let Selection {
        only,
        all,
        refresh,
        offline: offline_only,
        allow_expired,
    } = *selection;
    let store = Store::new(ctx.paths().cache_dir.clone());
    let records = ctx.state().repositories()?;
    if records.is_empty() {
        bail!(
            "no repositories are registered; add one with `nexa repo add <id> <url> --root-key \
             <fingerprint>`"
        );
    }
    let selected: Vec<_> = if all || only.is_empty() {
        records
            .into_iter()
            .filter(|record| record.enabled)
            .collect()
    } else {
        let mut picked = Vec::new();
        for id in only {
            let record = records
                .iter()
                .find(|record| &record.id == id)
                .ok_or_else(|| anyhow::anyhow!("repository `{id}` is not registered"))?;
            if !record.enabled {
                bail!("repository `{id}` is disabled");
            }
            picked.push(record.clone());
        }
        picked
    };
    if selected.is_empty() {
        bail!("nothing to sync: every registered repository is disabled");
    }

    if offline_only {
        return report_offline(&store, &selected, allow_expired, format);
    }

    let requests: Vec<SyncRequest> = selected
        .iter()
        .map(|record| SyncRequest {
            repository: record.clone(),
            refresh,
            pinned_fingerprints: record.root_fingerprints.clone(),
            trust_on_first_use: record.trust_on_first_use,
            max_body_bytes: 256 * 1024 * 1024,
            store: Store::new(ctx.paths().cache_dir.clone()),
        })
        .collect();

    let (outcomes, failure) = sync_all(&requests).await;
    for outcome in &outcomes {
        // The trust state is written only after the copy is live: a crash between the two leaves
        // a copy whose versions are newer than the record, which the next sync treats as a
        // rollback and refuses - loudly, and repairably by deleting the copy.
        ctx.state()
            .set_repository_trust(&outcome.id, &outcome.trust, outcome.synced_at)
            .with_context(|| format!("cannot record trust state for `{}`", outcome.id))?;
    }
    let rows: Vec<Row> = outcomes.iter().map(row_of).collect();
    if format.is_json() {
        output::json(&serde_json::json!({
            "repositories": rows,
            "error": failure.as_ref().map(ToString::to_string),
        }))?;
    } else {
        for (row, outcome) in rows.iter().zip(&outcomes) {
            print_row(format, row, outcome);
        }
    }
    if let Some(error) = failure {
        return Err(anyhow::Error::msg(format!("{error:#}")));
    }
    Ok(())
}

/// Refresh one registered repository, recording its trust state.
///
/// This is the same work `nexa sync <id>` does, factored out so `nexa update` reaches the one
/// implementation rather than a second copy of it: a refresh path that drifted from the sync path
/// would be a second definition of what "verified metadata" means.
///
/// # Errors
/// The repository is not registered, is disabled, or the sync failed. Nothing is written on
/// failure, so the previous verified copy stays usable.
pub async fn refresh_one(ctx: &Context, id: &str) -> Result<()> {
    let record = ctx
        .state()
        .repositories()?
        .into_iter()
        .find(|record| record.id == id)
        .ok_or_else(|| anyhow::anyhow!("repository `{id}` is not registered"))?;
    if !record.enabled {
        bail!("repository `{id}` is disabled");
    }
    let request = SyncRequest {
        repository: record.clone(),
        refresh: false,
        pinned_fingerprints: record.root_fingerprints.clone(),
        trust_on_first_use: record.trust_on_first_use,
        max_body_bytes: 256 * 1024 * 1024,
        store: Store::new(ctx.paths().cache_dir.clone()),
    };
    let (outcomes, failure) = sync_all(&[request]).await;
    for outcome in &outcomes {
        // Same order as `run`: the trust record follows the copy, never precedes it.
        ctx.state()
            .set_repository_trust(&outcome.id, &outcome.trust, outcome.synced_at)
            .with_context(|| format!("cannot record trust state for `{}`", outcome.id))?;
    }
    match failure {
        Some(error) => Err(anyhow::Error::msg(format!("{error:#}"))),
        None => Ok(()),
    }
}

fn print_row(_format: Format, row: &Row, outcome: &SyncOutcome) {
    if outcome.up_to_date {
        output::line(format!(
            "{}  up to date  (targets {}, verified {})",
            row.id,
            row.targets_version.unwrap_or_default(),
            row.synced_at.as_deref().unwrap_or("-")
        ));
        return;
    }
    let verb = if outcome.root_rotated {
        "synced, root rotated"
    } else {
        "synced"
    };
    output::line(format!(
        "{}  {verb}  targets {}  {} files  {} KiB",
        row.id,
        row.targets_version.unwrap_or_default(),
        row.files,
        row.bytes / 1024
    ));
    output::note(format!(
        "root of trust {} (metadata valid until {})",
        row.root_fingerprint,
        row.expires.as_deref().unwrap_or("-")
    ));
}

fn report_offline(
    store: &Store,
    records: &[nexa_state::RepositoryRecord],
    allow_expired: bool,
    format: Format,
) -> Result<()> {
    let now = Utc::now();
    let mut rows = Vec::new();
    let mut oldest = None;
    for record in records {
        let copy = offline(store, &record.id, now, allow_expired)?;
        let record_data = copy.record().clone();
        let age = now.signed_duration_since(record_data.synced_at);
        oldest = Some(oldest.map_or(age, |worst: chrono::Duration| worst.max(age)));
        rows.push(serde_json::json!({
            "id": record.id,
            "synced_at": record_data.synced_at.to_rfc3339(),
            "age_seconds": age.num_seconds(),
            "expires": record_data.expires.to_rfc3339(),
            "expired": record_data.expires <= now,
            "channels": record_data.channels,
            "files": record_data.files,
            "bytes": record_data.bytes,
            "targets_version": record_data.versions.targets,
            "root_fingerprint": record_data.root_fingerprint,
        }));
        if !format.is_json() {
            let state = if record_data.expires <= now {
                "EXPIRED".to_string()
            } else {
                format!("valid until {}", record_data.expires.to_rfc3339())
            };
            output::line(format!(
                "{}  {}  {} files  {}",
                record.id,
                human_age(age),
                record_data.files,
                state
            ));
        }
    }
    if format.is_json() {
        return output::json(&serde_json::json!({
            "offline": true,
            "repositories": rows,
        }));
    }
    if let Some(age) = oldest {
        output::note(format!(
            "metadata is {} old; the network was not used",
            human_age(age)
        ));
    }
    Ok(())
}

fn human_age(age: chrono::Duration) -> String {
    let seconds = age.num_seconds().max(0);
    if seconds < 90 {
        format!("{seconds}s")
    } else if seconds < 90 * 60 {
        format!("{}m", seconds / 60)
    } else if seconds < 36 * 3600 {
        format!("{}h", seconds / 3600)
    } else {
        format!("{}d", seconds / 86_400)
    }
}
