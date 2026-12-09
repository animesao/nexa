//! `nexa backend list|info|doctor|forget`.
//!
//! These report what is *there*, not what Nexa wishes were there. A backend that is installed but
//! whose manager will not answer is listed with the reason, and a capability it lacks is a line of
//! output rather than a runtime surprise.

use std::fmt::Write as _;

use anyhow::Result;
use nexa_platform::{BackendId, Detector, Manager};
use serde::Serialize;

use crate::backends;
use crate::context::Context;
use crate::output::{self, Format};

/// One row of `nexa backend list`.
#[derive(Debug, Clone, Serialize)]
pub struct Listing {
    /// Stable backend name.
    pub backend: &'static str,
    /// Whether it can be used on this machine.
    pub available: bool,
    /// Version of its primary tool.
    pub version: Option<String>,
    /// Why it is not available.
    pub reason: Option<String>,
    /// Whether it manages system packages or user applications.
    pub scope: &'static str,
    /// What it can do.
    pub capabilities: Vec<&'static str>,
}

/// `nexa backend list`.
///
/// # Errors
/// Serialisation failures.
pub fn list(format: Format) -> Result<()> {
    let platform = Detector::live().detect().platform;
    let rows: Vec<Listing> = platform.managers.iter().map(row).collect();
    if format.is_json() {
        return output::json(&rows);
    }
    output::line("backend    scope    available  version    capabilities");
    for listing in &rows {
        output::line(format!(
            "{:<10} {:<8} {:<10} {:<10} {}",
            listing.backend,
            listing.scope,
            if listing.available { "yes" } else { "no" },
            listing.version.as_deref().unwrap_or("-"),
            if listing.capabilities.is_empty() {
                "none".to_string()
            } else {
                listing.capabilities.join(",")
            }
        ));
        if let Some(reason) = &listing.reason {
            output::note(format!("{}: {reason}", listing.backend));
        }
    }
    Ok(())
}

fn row(manager: &Manager) -> Listing {
    let scope = if manager.backend.is_system_manager() {
        "system"
    } else {
        "user"
    };
    Listing {
        backend: manager.backend.as_str(),
        available: manager.available(),
        version: manager.version().map(ToString::to_string),
        reason: manager.unavailable.clone(),
        scope,
        capabilities: backends::capabilities_for(manager.backend)
            .iter()
            .map(|capability| capability.as_str())
            .collect(),
    }
}

/// `nexa backend info <name>`.
///
/// # Errors
/// An unknown backend name, or serialisation.
pub fn info(name: &str, format: Format) -> Result<()> {
    let backend = BackendId::parse(name).ok_or_else(|| {
        anyhow::anyhow!(
            "unknown backend `{name}`; known backends: {}",
            BackendId::all()
                .iter()
                .map(|backend| backend.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    let platform = Detector::live().detect().platform;
    let manager = platform
        .managers
        .iter()
        .find(|manager| manager.backend == backend);
    let capabilities = backends::capabilities_for(backend);
    let detail = Detail {
        backend: backend.as_str(),
        description: describe(backend),
        available: manager.is_some_and(Manager::available),
        version: manager.and_then(|manager| manager.version().map(ToString::to_string)),
        reason: manager.and_then(|manager| manager.unavailable.clone()),
        tools: manager.map_or_else(Vec::new, |manager| {
            manager
                .tools
                .iter()
                .map(|tool| ToolRow {
                    name: tool.name.clone(),
                    path: tool.path.display().to_string(),
                    version: tool.version.clone(),
                })
                .collect()
        }),
        capabilities: capabilities
            .iter()
            .map(|capability| CapabilityRow {
                name: capability.as_str(),
                description: capability.description(),
            })
            .collect(),
        status: implementation_status(backend),
    };
    if format.is_json() {
        return output::json(&detail);
    }
    output::line(format!("{} — {}", detail.backend, detail.description));
    output::line(format!(
        "available: {}   version: {}   status: {}",
        detail.available,
        detail.version.as_deref().unwrap_or("unknown"),
        detail.status
    ));
    if let Some(reason) = &detail.reason {
        output::note(reason);
    }
    for tool in &detail.tools {
        output::line(format!(
            "  tool {}: {} ({})",
            tool.name,
            tool.path,
            tool.version.as_deref().unwrap_or("no version")
        ));
    }
    output::line("capabilities:");
    for capability in &detail.capabilities {
        output::line(format!(
            "  {:<30} {}",
            capability.name, capability.description
        ));
    }
    Ok(())
}

/// `nexa backend doctor [name]`.
///
/// Runs each backend's own `health_check`, which asks the manager rather than the filesystem.
///
/// # Errors
/// Serialisation failures. Individual backend failures are reported, not propagated.
pub async fn doctor(name: Option<&str>, format: Format) -> Result<()> {
    let platform = Detector::live().detect().platform;
    let selected: Vec<BackendId> = match name {
        Some(name) => vec![
            BackendId::parse(name).ok_or_else(|| anyhow::anyhow!("unknown backend `{name}`"))?,
        ],
        None => platform
            .managers
            .iter()
            .filter(|manager| manager.available())
            .map(|manager| manager.backend)
            .collect(),
    };
    let mut reports = Vec::new();
    for backend in selected {
        match backends::adapter(backend, platform.privilege.is_root) {
            Some(adapter) => match adapter.health_check().await {
                Ok(report) => reports.push(report),
                Err(error) => reports.push(nexa_backend::HealthReport {
                    backend: backend.as_str().to_string(),
                    usable: false,
                    version: None,
                    locked: false,
                    privileged: platform.privilege.is_root,
                    problems: vec![error.to_string()],
                }),
            },
            None => {
                // Nix and AppImage do not implement `SystemBackend`; say so rather than pretending
                // they passed a check that never ran.
                reports.push(nexa_backend::HealthReport {
                    backend: backend.as_str().to_string(),
                    usable: false,
                    version: None,
                    locked: false,
                    privileged: platform.privilege.is_root,
                    problems: vec![
                        "this backend is driven through a different interface; `nexa doctor` \
                         checks it"
                            .to_string(),
                    ],
                });
            }
        }
    }
    if format.is_json() {
        return output::json(&reports);
    }
    if reports.is_empty() {
        output::note("no backend is available on this machine");
        return Ok(());
    }
    for report in &reports {
        output::line(format!(
            "{}: {} ({})",
            report.backend,
            if report.usable {
                "usable"
            } else {
                "not usable"
            },
            report.version.as_deref().unwrap_or("version unknown")
        ));
        for problem in &report.problems {
            output::note(format!("{}: {problem}", report.backend));
        }
    }
    Ok(())
}

/// `nexa backend forget <id>`.
///
/// Refuses an identifier that is not one of the journalled ones, so a typo cannot delete a file and
/// so the command cannot be talked into touching a path outside the journal directory.
///
/// # Errors
/// An unknown identifier, or a journal that cannot be read.
pub fn forget(ctx: &Context, id: &str, format: Format) -> Result<()> {
    let journal = nexa_backend_native::Journal::at(super::doctor::nexa_journal_dir(ctx));
    let (pending, problems) = journal.pending();
    let known = pending.iter().any(|entry| entry.id == id);
    if !known {
        let mut message = format!("no interrupted operation with id `{id}` is recorded");
        if pending.is_empty() {
            message.push_str("; the journal is empty");
        } else {
            let ids = pending
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let _ = write!(message, "; recorded ids: {ids}");
        }
        for problem in problems {
            let _ = write!(message, "\nnote: {problem}");
        }
        return Err(anyhow::anyhow!(message));
    }
    if !journal.forget(id) {
        return Err(anyhow::anyhow!(
            "could not remove the journal entry `{id}` from {}",
            journal.dir().display()
        ));
    }
    if format.is_json() {
        return output::json(&serde_json::json!({ "forgotten": id }));
    }
    output::line(format!("forgot the record of {id}"));
    Ok(())
}

/// The full description of one backend.
#[derive(Debug, Clone, Serialize)]
pub struct Detail {
    /// Backend name.
    pub backend: &'static str,
    /// One sentence.
    pub description: &'static str,
    /// Whether it can be used here.
    pub available: bool,
    /// Version.
    pub version: Option<String>,
    /// Why not, when unavailable.
    pub reason: Option<String>,
    /// The executables found.
    pub tools: Vec<ToolRow>,
    /// Capabilities with descriptions.
    pub capabilities: Vec<CapabilityRow>,
    /// `supported`, `partial`, `experimental`, `planned` or `unsupported` — the platform-support
    /// vocabulary. This field is about Nexa's code, so it is constant per backend; whether the
    /// backend can be used *on this machine* is `available`, above.
    pub status: &'static str,
}

/// One executable.
#[derive(Debug, Clone, Serialize)]
pub struct ToolRow {
    /// Role name.
    pub name: String,
    /// Path.
    pub path: String,
    /// Version the tool reported.
    pub version: Option<String>,
}

/// One capability.
#[derive(Debug, Clone, Serialize)]
pub struct CapabilityRow {
    /// Machine name.
    pub name: &'static str,
    /// What it means.
    pub description: &'static str,
}

fn describe(backend: BackendId) -> &'static str {
    match backend {
        BackendId::Nix => "Nix, on NixOS or on any distribution where Nix is installed",
        BackendId::Apt => "apt/dpkg, the Debian family's package manager",
        BackendId::Dnf => "dnf, the Fedora and RHEL family's package manager",
        BackendId::Pacman => "pacman, Arch Linux and its descendants",
        BackendId::Zypper => "zypper, openSUSE and SUSE",
        BackendId::Apk => "apk, Alpine Linux and postmarketOS",
        BackendId::Xbps => "xbps, Void Linux",
        BackendId::Portage => "portage/emerge, Gentoo",
        BackendId::Flatpak => "Flatpak applications from remotes you configured",
        BackendId::Snap => "snaps, when snapd is installed",
        BackendId::AppImage => "AppImage files that Nexa itself stores and registers",
    }
}

/// The implementation status, using the documented vocabulary.
///
/// This is a claim about *Nexa's code*, not about this machine, and it lives here so `nexa backend
/// info` cannot say something the support table does not. No status is ever upgraded by a test
/// that only exercised argument vectors; see `docs/cross-distribution/platform-support.md` for
/// what each one is backed by.
fn implementation_status(backend: BackendId) -> &'static str {
    match backend {
        // Exercised end to end on the NixOS CI VM, and on the Nix backend's own fake-Nix tests.
        BackendId::Nix => "supported",
        // The `live` matrix of the `Platforms` workflow installs a real package, confirms it
        // against the manager's own listing, verifies it, refreshes metadata, upgrades it, removes
        // it, checks that the ledger agrees, and refuses to remove a package Nexa never installed —
        // inside debian:12, ubuntu:24.04, fedora:40, archlinux, alpine:3.20 and
        // opensuse/tumbleweed. `docs/cross-distribution/testing.md` names the job.
        BackendId::Apt
        | BackendId::Dnf
        | BackendId::Pacman
        | BackendId::Zypper
        | BackendId::Apk => "supported",
        // The same read-only matrix runs the real binary in a Void and a Gentoo container and
        // asserts detection, discovery, version and capabilities — but no job installs there yet,
        // so the install argv is only asserted by a fake. "Partial" is the honest word until a
        // `live` matrix entry exists for them; the blocker is the image, not the adapter.
        BackendId::Xbps | BackendId::Portage => "partial",
        // Optional integrations: the code exists, and a machine without the tool is the normal
        // case. Flatpak and AppImage are exercised against fake executables, not a live install.
        BackendId::Flatpak => "partial",
        BackendId::AppImage => "partial",
        // Snap is written but nothing in CI drives a real snapd.
        BackendId::Snap => "experimental",
    }
}

#[cfg(test)]
mod status_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::implementation_status;
    use nexa_platform::BackendId;

    /// The line between a claim and a hope, exactly as the support table draws it.
    ///
    /// Every `supported` here names a test that installed and removed a real package with that
    /// manager, and every non-`supported` names the job that does not exist yet. If a status is
    /// ever raised without the corresponding job, this test is where the argument has to happen.
    #[test]
    fn supported_means_a_live_lifecycle_ran() {
        for backend in [
            BackendId::Apt,
            BackendId::Dnf,
            BackendId::Pacman,
            BackendId::Zypper,
            BackendId::Apk,
        ] {
            assert_eq!(
                implementation_status(backend),
                "supported",
                "{backend:?} runs the live lifecycle in the Platforms matrix"
            );
        }
        // Real code, no live install: the containers exist but the job does not drive them.
        for backend in [BackendId::Xbps, BackendId::Portage] {
            assert_eq!(implementation_status(backend), "partial", "{backend:?}");
        }
        // Never driven against the real tool at all.
        assert_eq!(implementation_status(BackendId::Snap), "experimental");
    }
}
