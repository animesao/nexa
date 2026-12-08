//! `nexa verify` - check that what Nexa installed is still there and intact.
//!
//! Two halves, because Nexa installs two ways. The Nix profile's store paths are hashed and
//! compared. A package installed through a distribution manager is looked for in that manager's
//! own listing — the same question `nexa remove` asks before it touches anything — so `verify` can
//! report "Nexa recorded this install and the manager no longer has it" instead of saying nothing
//! about half the machine.

use anyhow::Result;
use nexa_backend::StorePath;
use nexa_state::{OperationKind, OperationStatus, Scope as StoreScope};
use serde::Serialize;

use crate::context::Context;
use crate::output::{self, Format};

/// The verification report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// Paths that verified.
    pub ok: usize,
    /// Paths whose content is wrong.
    pub corrupt: Vec<String>,
    /// Paths the profile references but the store does not have.
    pub missing: Vec<String>,
    /// Packages Nexa installed through a manager that the manager no longer lists, as
    /// `backend:identifier`.
    ///
    /// These are not store corruption: the ledger says Nexa put them there, the manager disagrees.
    /// Reporting them separately is the difference between "your files are damaged" and "the ledger
    /// is out of date", and only the first is something a reinstall fixes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub absent: Vec<String>,
    /// What could not be checked, and why. Never silently folded into `ok`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_checked: Vec<String>,
}

impl Report {
    /// Whether everything is intact.
    #[must_use]
    pub fn is_healthy(&self) -> bool {
        self.corrupt.is_empty() && self.missing.is_empty() && self.absent.is_empty()
    }
}

/// Run the command.
///
/// # Errors
/// Backend failures, or a state failure while recording the operation.
pub async fn run(ctx: &Context, profile_name: &str, format: Format) -> Result<Report> {
    let profile = ctx.user_profile(profile_name)?;
    let mut not_checked = Vec::new();
    let installed = match ctx.backend().list_installed(&profile).await {
        Ok(packages) => packages,
        Err(nexa_backend::BackendError::NotFound { .. }) => Vec::new(),
        // No Nix on this machine is not a verification failure: on a distribution where Nexa
        // installs through apt or flatpak, the profile is simply empty. Reporting an error would
        // make `verify` unusable exactly where the native path is the only path.
        Err(nexa_backend::BackendError::NotInstalled { .. }) => {
            not_checked.push(
                "the Nix profile: `nix` is not installed, so no store path could be hashed"
                    .to_string(),
            );
            Vec::new()
        }
        Err(error) => return Err(error.into()),
    };
    let paths: Vec<StorePath> = installed
        .iter()
        .filter_map(|package| package.store_path.clone())
        .collect();

    let operation = ctx.state().begin_operation(
        OperationKind::Verify,
        StoreScope::User,
        &serde_json::json!({ "profile": profile_name }).to_string(),
        false,
    )?;
    let result = ctx.backend().verify(&paths).await;
    let report = match result {
        Ok(verification) => {
            ctx.state().finish_operation_with_generation(
                operation,
                if verification.is_healthy() {
                    OperationStatus::Succeeded
                } else {
                    OperationStatus::Failed
                },
                None,
                None,
            )?;
            Report {
                ok: verification.ok.len(),
                corrupt: verification
                    .corrupt
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
                missing: verification
                    .missing
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
                absent: Vec::new(),
                not_checked,
            }
        }
        Err(error) => {
            let detail = error.to_string();
            ctx.state()
                .finish_operation(operation, OperationStatus::Failed, Some(&detail))?;
            return Err(error.into());
        }
    };

    // The native half: every package Nexa installed through a manager, asked of that manager.
    let (absent, unchecked) = native_absent(ctx).await;
    let mut report = report;
    report.absent = absent;
    report.not_checked.extend(unchecked);

    if format.is_json() {
        return output::json(&report).map(|()| report);
    }
    output::line(format!("{} path(s) verified", report.ok));
    for path in &report.corrupt {
        output::line(format!("  corrupt  {path}"));
    }
    for path in &report.missing {
        output::line(format!("  missing  {path}"));
    }
    for entry in &report.absent {
        output::line(format!("  absent   {entry}"));
    }
    for entry in &report.not_checked {
        output::line(format!("  skipped  {entry}"));
    }
    if !report.corrupt.is_empty() || !report.missing.is_empty() {
        output::warn("store damage detected; reinstall the affected packages");
    }
    if !report.absent.is_empty() {
        output::warn(
            "a package Nexa recorded as installed is gone from its manager; run `nexa remove` to \
             let it reconcile, or install it again",
        );
    }
    Ok(report)
}

/// Ask each manager that owns a ledger record whether it still has the package.
///
/// Read-only: `list_installed` on every adapter runs the manager's listing command and nothing
/// else, and a manager without a `SystemBackend` (nix, appimage) is skipped by name rather than
/// guessed at. One listing per backend, so a machine with twenty recorded packages asks once.
async fn native_absent(ctx: &Context) -> (Vec<String>, Vec<String>) {
    let Ok(records) = ctx.state().install_records() else {
        return (
            Vec::new(),
            vec!["the ledger could not be read, so native installs were not checked".to_string()],
        );
    };
    // An install a confirmed `nexa remove` has since taken away is not something to ask the
    // manager about: asking kept reporting a package Nexa had itself removed as absent, which made
    // a clean machine look broken. The live apt job caught it.
    let records = match ctx.state().removals() {
        Ok(removals) => nexa_state::still_installed(records, &removals),
        Err(error) => {
            return (
                Vec::new(),
                vec![format!(
                    "the ledger's removals could not be read, so native installs were not checked: \
                     {error}"
                )],
            );
        }
    };
    let privilege = crate::platform_report().platform.privilege;
    let privileged = privilege.is_root || privilege.unprivileged_package_management;
    // Backend -> the names Nexa recorded for it. `InstallRecord.package` is the identifier in
    // the backend's own vocabulary (what `remove` uses), which is exactly what the listing holds.
    let mut wanted: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for record in records {
        wanted
            .entry(record.backend.clone())
            .or_default()
            .push(record.package.clone());
    }
    let mut absent = Vec::new();
    let mut not_checked = Vec::new();
    for (backend, packages) in wanted {
        let Some(id) = nexa_platform::BackendId::parse(&backend) else {
            not_checked.push(format!("{backend}: it is not a backend this build knows"));
            continue;
        };
        let Some(adapter) = crate::backends::adapter(id, privileged) else {
            not_checked.push(format!(
                "{backend}: it has no `SystemBackend`, so Nexa cannot list it"
            ));
            continue;
        };
        match adapter.list_installed().await {
            Ok(listed) => {
                for package in packages {
                    // The same exact rule `execute` confirms with: `libfoo:amd64` is `libfoo`, and
                    // nothing else is a match.
                    let present = listed
                        .iter()
                        .any(|entry| nexa_exec::matches_identifier(entry, &package));
                    if !present {
                        absent.push(format!("{backend}:{package}"));
                    }
                }
            }
            Err(error) => not_checked.push(format!("{backend}: {error}")),
        }
    }
    (absent, not_checked)
}
