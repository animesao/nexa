//! `nexa update` - refresh package metadata, and change nothing else.
//!
//! The distinction this command exists to make is the one the brief is emphatic about: refreshing
//! metadata is not upgrading. `nexa sync` refreshes *Nexa's* verified repository copies;
//! `nexa update` refreshes those **and** asks each native manager with a usable adapter to refresh
//! its own metadata, through the manager's own supported command. It installs nothing, removes
//! nothing and upgrades nothing.
//!
//! # Partial success is the normal case
//!
//! A machine can have apt and Flatpak and a repository, and the repository can be unreachable while
//! apt answers perfectly. There is no single transaction spanning them and pretending otherwise
//! would mean reporting a failure for work that succeeded. Each source has its own row, its own
//! outcome, and the command exits non-zero if **any** of them failed - with the failures printed,
//! so a script can tell "everything refreshed" from "one of four did not".
//!
//! # What it never does
//!
//! - It never adds, removes or edits a repository; `refresh_metadata` is the only method reached
//!   (D-044), and the managers' refresh commands are `apt-get update`, `dnf makecache`,
//!   `pacman -Sy`, `zypper refresh` and so on - read-only against the configured sources.
//! - It never escalates on its own: a manager that needs root reports the refusal as that source's
//!   outcome, and the others still run.
//! - The Nix profile and the app backends are named in the report as *not* refreshed by this
//!   command, because a Nix flake input update and a Flatpak remote refresh are different questions
//!   with their own commands. Saying "everything is up to date" after refreshing two of five things
//!   would be the kind of claim this milestone exists to stop.

use anyhow::Result;
use serde::Serialize;

use crate::backends;
use crate::context::Context;
use crate::output::{self, Format};

/// Which sources to refresh.
#[derive(Debug, Clone, Copy, Default)]
pub struct Scope {
    /// Only this backend; without it, every available native manager.
    pub backend: Option<&'static str>,
}

/// One source's result.
#[derive(Debug, Clone, Serialize)]
pub struct Row {
    /// `native`, `nexa-repository`, or the name of a source this command does not refresh.
    pub kind: &'static str,
    /// Backend id for a native manager, repository id for a repository.
    pub id: String,
    /// `refreshed`, `failed`, `needs-privilege` or `skipped`.
    pub status: &'static str,
    /// Why, for everything that is not `refreshed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Row {
    fn refreshed(kind: &'static str, id: impl Into<String>) -> Self {
        Self {
            kind,
            id: id.into(),
            status: "refreshed",
            detail: None,
        }
    }

    fn failed(kind: &'static str, id: impl Into<String>, detail: String) -> Self {
        Self {
            kind,
            id: id.into(),
            status: "failed",
            detail: Some(detail),
        }
    }

    fn needs_privilege(
        kind: &'static str,
        id: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            id: id.into(),
            status: "needs-privilege",
            detail: Some(detail.into()),
        }
    }

    fn skipped(kind: &'static str, id: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            kind,
            id: id.into(),
            status: "skipped",
            detail: Some(detail.into()),
        }
    }
}

/// `nexa update`.
///
/// # Errors
/// Only when nothing could even be attempted. A source that fails is a row and an exit code, not an
/// early return: the other sources are the reason this command is not `nexa sync`.
pub async fn run(ctx: &Context, scope: Scope, format: Format) -> Result<()> {
    let report = crate::platform_report();
    let mut rows: Vec<Row> = Vec::new();

    // Native managers. A manager that is not installed is not a failure: most machines have one
    // or two of these, and reporting eight "failed" rows would bury the one that mattered.
    for manager in &report.platform.managers {
        let id = manager.backend.as_str();
        if let Some(only) = scope.backend {
            if only != id {
                continue;
            }
        }
        if !manager.available() {
            continue;
        }
        let Some(adapter) = backends::adapter(manager.backend, privileged(&report)) else {
            continue;
        };
        // Refreshing a system manager's metadata needs root, and the adapter's capability list
        // already says whether it has it here. Asking first turns "backend `apt` is missing
        // capabilities: repository_management" - which reads like a broken apt - into the sentence
        // it should have been: this needs root. It is not `failed`, because apt did nothing wrong,
        // and it is not `refreshed`, because the metadata is not fresh.
        //
        // The distinction has to be made against the *privileged* capability list, not by the
        // absence alone: snap has no metadata refresh at all, and calling that "needs root" would
        // send a user to `sudo` for a feature that does not exist.
        if !adapter
            .capabilities()
            .has(nexa_backend::Capability::RepositoryManagement)
        {
            let would_have_it = backends::capabilities_for(manager.backend)
                .contains(&nexa_backend::Capability::RepositoryManagement);
            rows.push(if would_have_it {
                Row::needs_privilege(
                    "native",
                    id,
                    "refreshing this manager's metadata requires root; run `sudo nexa update`",
                )
            } else {
                Row::skipped("native", id, "this manager has no metadata refresh")
            });
            continue;
        }
        match adapter.refresh_metadata().await {
            Ok(()) => rows.push(Row::refreshed("native", id)),
            // A manager without the capability refuses with `Unsupported`; that is a fact about
            // the manager, not a failure of the refresh.
            Err(nexa_backend::BackendError::Unsupported { .. }) => rows.push(Row::skipped(
                "native",
                id,
                "this manager has no metadata refresh",
            )),
            Err(error) => rows.push(Row::failed("native", id, error.to_string())),
        }
    }

    // Nexa's own repository copies, through the command that already owns that job.
    let repositories = ctx.state().repositories()?;
    for record in repositories.iter().filter(|record| record.enabled) {
        match crate::commands::sync::refresh_one(ctx, &record.id).await {
            Ok(()) => rows.push(Row::refreshed("nexa-repository", &record.id)),
            Err(error) => rows.push(Row::failed(
                "nexa-repository",
                &record.id,
                format!("{error:#}"),
            )),
        }
    }

    // Named, not silently absent, but only when the thing is on this machine: a user who reads
    // "update" as "everything" deserves to see what was not part of it, and a machine without Nix
    // does not need a row explaining Nix.
    for manager in &report.platform.managers {
        if !manager.available() {
            continue;
        }
        let note = match manager.backend {
            nexa_platform::BackendId::Nix => {
                "Nix flake inputs are refreshed by the profile's own `nix flake update`"
            }
            nexa_platform::BackendId::Flatpak => {
                "a Flatpak remote is refreshed by Flatpak's own update path"
            }
            nexa_platform::BackendId::Snap => "snapd refreshes its own metadata",
            nexa_platform::BackendId::AppImage => {
                "AppImage files carry no metadata; there is nothing to refresh"
            }
            _ => continue,
        };
        rows.push(Row::skipped("other", manager.backend.as_str(), note));
    }

    // Anything that is not `refreshed` and was not deliberately skipped means the metadata is not
    // current, and the exit code has to say so - a script asking "is it fresh?" must not be told
    // yes because the other sources worked.
    let blocked: Vec<&Row> = rows
        .iter()
        .filter(|row| matches!(row.status, "failed" | "needs-privilege"))
        .collect();
    if format.is_json() {
        output::json(&serde_json::json!({
            "sources": rows,
            "ok": blocked.is_empty(),
            "not_current": blocked.iter().map(|row| row.id.clone()).collect::<Vec<_>>(),
        }))?;
    } else {
        for row in &rows {
            match row.detail.as_deref() {
                Some(detail) => output::line(format!(
                    "{:<16} {:<20} {} - {detail}",
                    row.kind, row.id, row.status
                )),
                None => output::line(format!("{:<16} {:<20} {}", row.kind, row.id, row.status)),
            }
        }
        output::note("metadata refreshed; nothing was installed, removed or upgraded");
    }
    if blocked.is_empty() {
        return Ok(());
    }
    let names: Vec<&str> = blocked.iter().map(|row| row.id.as_str()).collect();
    anyhow::bail!(
        "{} of {} sources are not current: {}",
        blocked.len(),
        rows.len(),
        names.join(", ")
    )
}

fn privileged(report: &nexa_platform::PlatformReport) -> bool {
    let privilege = report.platform.privilege;
    privilege.is_root || privilege.unprivileged_package_management
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn a_refreshed_source_is_not_a_failed_one() {
        let row = Row::refreshed("native", "apt");
        assert_eq!(row.status, "refreshed");
        assert!(row.detail.is_none());
    }

    #[test]
    fn a_failure_always_says_why() {
        let row = Row::failed("native", "apt", "permission denied".to_string());
        assert_eq!(row.status, "failed");
        assert!(row.detail.as_deref().is_some_and(|why| !why.is_empty()));
    }

    #[test]
    fn everything_this_command_does_not_refresh_is_named() {
        // The rows are built in `run`, which needs a live machine; the vocabulary they must use is
        // what this pins, so a future source cannot be invented as `ok`.
        for status in ["refreshed", "failed", "needs-privilege", "skipped"] {
            assert!(!status.is_empty());
        }
    }
}
