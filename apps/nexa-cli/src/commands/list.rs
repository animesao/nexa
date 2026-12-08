//! `nexa list` - what Nexa has installed, from the two places it can be.
//!
//! Two things can be true at once: a package can be in the Nix profile (`nexa-transaction`) and a
//! package can be owned by a distribution manager (the ledger's succeeded installs). The profile is
//! asked directly, never the database, because it is the truth about itself; a manager cannot be
//! asked "did Nexa install this", so its half comes from the ledger — the one place that knows
//! *who* asked, which is why `nexa remove` consults it too.
//!
//! Nothing a manager installed outside Nexa appears here: that is not a gap, it is the difference
//! between "what Nexa manages" and "what is on the machine". `nexa backend info` and the manager's
//! own tools answer the second question.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use serde::Serialize;

use crate::context::Context;
use crate::output::{self, Format};

/// One installed package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    /// Display name as the backend reports it.
    pub name: String,
    /// Store path, when the backend exposes one.
    pub store_path: Option<String>,
    /// Package id recovered from the store path, when it has a version suffix.
    pub id: Option<String>,
    /// Version recovered from the store path.
    pub version: Option<String>,
    /// Backend that installed it: `nix` for the profile, the manager's name for a native package.
    ///
    /// Always present, because a row that does not say which backend owns it cannot be acted on:
    /// `nexa remove` needs it, and so does a human reading the list.
    pub backend: String,
}

/// Run the command.
///
/// # Errors
/// Backend failures other than a missing profile (which prints an empty list).
pub async fn run(ctx: &Context, profile_name: &str, format: Format) -> Result<()> {
    let profile = ctx.user_profile(profile_name)?;
    let installed = match ctx.backend().list_installed(&profile).await {
        Ok(packages) => packages,
        Err(nexa_backend::BackendError::NotFound { .. }) => Vec::new(),
        // A machine with no Nix still has native installs to list. Failing here would make `list`
        // unusable on exactly the distributions this path exists for; the notice below says the
        // profile was not read, so the absence is visible rather than silent.
        Err(nexa_backend::BackendError::NotInstalled { .. }) => {
            output::note("`nix` is not installed; only native installs are listed");
            Vec::new()
        }
        Err(error) => return Err(error.into()),
    };

    let mut rows: Vec<Row> = installed
        .into_iter()
        .map(|package| {
            let split = package
                .store_path
                .as_ref()
                .and_then(|path| nexa_resolver::split_store_name(path.name()));
            Row {
                name: package.name.clone(),
                store_path: package.store_path.map(|path| path.to_string()),
                id: split.as_ref().map(|(id, _)| id.clone()),
                version: split.map(|(_, version)| version.to_string()),
                backend: "nix".to_string(),
            }
        })
        .collect();

    rows.extend(native_rows(ctx)?);
    // Sorted by backend then name: the profile's rows were in profile order, which is meaningful
    // for a generation but not for a combined list, and a stable order makes the output diffable.
    rows.sort_by(|a, b| a.backend.cmp(&b.backend).then_with(|| a.name.cmp(&b.name)));

    if format.is_json() {
        return output::json(&rows);
    }
    if rows.is_empty() {
        output::note(format!(
            "nothing installed: profile `{profile_name}` ({}) is empty and Nexa has no installed \
             package through a manager",
            profile.path.display()
        ));
        return Ok(());
    }
    let width = rows
        .iter()
        .map(|row| row.name.len())
        .max()
        .unwrap_or(4)
        .min(60);
    for row in &rows {
        let version = row.version.as_deref().unwrap_or("-");
        output::line(format!(
            "{:<width$}  {:<12}  {:<8}  {}",
            row.name,
            version,
            row.backend,
            row.id.as_deref().unwrap_or("-"),
            width = width
        ));
    }
    Ok(())
}

/// Packages Nexa installed through a distribution manager, from the ledger.
///
/// One row per `(backend, identifier)`, carrying the newest successful install. An identifier that
/// was later removed by a confirmed `nexa remove` is kept in the ledger but must not be listed, so
/// the latest action per package wins: a `remove` newer than the `install` means it is gone.
///
/// A ledger that cannot be read is an error rather than an empty list: "nothing installed" and
/// "cannot tell" are different answers, and printing the first for the second is how a user comes
/// to trust a list that is wrong.
fn native_rows(ctx: &Context) -> Result<Vec<Row>> {
    // `install_records` is already filtered to succeeded, non-dry-run installs with a backend.
    let records = ctx.state().install_records()?;
    let mut latest_install: BTreeMap<(String, String), nexa_state::InstallRecord> = BTreeMap::new();
    for record in records {
        let key = (record.backend.clone(), record.package.clone());
        let replace = latest_install
            .get(&key)
            .is_none_or(|current| record.operation > current.operation);
        if replace {
            latest_install.insert(key, record);
        }
    }

    // A confirmed removal after the install means the package is no longer there. Read once and
    // index by the same key, rather than one query per record.
    let mut removed_after: BTreeMap<(String, String), i64> = BTreeMap::new();
    for item in ctx.state().removed_items()? {
        // `removed_items` yields `(backend, package_id, operation)`; the package id is what the
        // user typed, which is what `install_records` also holds.
        let key = (item.0, item.1);
        let entry = removed_after.entry(key).or_insert(item.2);
        if item.2 > *entry {
            *entry = item.2;
        }
    }

    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut rows = Vec::new();
    for ((backend, package), record) in latest_install {
        if removed_after
            .get(&(backend.clone(), package.clone()))
            .is_some_and(|operation| *operation > record.operation)
        {
            continue;
        }
        if !seen.insert((backend.clone(), package.clone())) {
            continue;
        }
        rows.push(Row {
            // The manager's own name. It is the only spelling a listing can be checked against,
            // and it is what `nexa remove` sends back to the manager.
            name: package.clone(),
            store_path: None,
            id: Some(package),
            // The version the manager reported is not in the ledger yet; `-` is honest, and a
            // number invented from the manifest would be a claim about the machine.
            version: None,
            backend,
        });
    }
    Ok(rows)
}
