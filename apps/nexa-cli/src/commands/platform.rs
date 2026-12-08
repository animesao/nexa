//! `nexa platform …`: what this machine is, and what Nexa can do on it.
//!
//! The JSON here is a documented contract (`docs/cross-distribution/platform-support.md`): field
//! names do not change within a release line, and every backend appears whether or not it is
//! usable, so a consumer never has to distinguish "absent" from "unavailable".

use anyhow::Result;
use nexa_backend::Capability;
use nexa_platform::{Detector, PlatformReport};
use serde::Serialize;

use crate::output::{self, Format};

/// `nexa platform` / `nexa platform detect`.
///
/// # Errors
/// Only serialisation failures: detection itself always produces a report, with notices explaining
/// anything it could not determine.
pub fn detect(format: Format) -> Result<()> {
    let report = Detector::live().detect();
    if format.is_json() {
        return output::json(&report);
    }
    render(&report);
    Ok(())
}

/// `nexa platform backends`.
///
/// # Errors
/// Serialisation failures.
pub fn backends(format: Format) -> Result<()> {
    let report = Detector::live().detect();
    if format.is_json() {
        let rows: Vec<BackendRow> = report
            .platform
            .managers
            .iter()
            .map(|manager| BackendRow {
                backend: manager.backend.as_str(),
                available: manager.available(),
                version: manager.version().map(ToString::to_string),
                reason: manager.unavailable.clone(),
            })
            .collect();
        return output::json(&rows);
    }
    output::line("backend   available  version   note");
    for manager in &report.platform.managers {
        output::line(format!(
            "{:<9} {:<10} {:<9} {}",
            manager.backend.as_str(),
            if manager.available() { "yes" } else { "no" },
            manager.version().unwrap_or("-"),
            manager.unavailable.clone().unwrap_or_default()
        ));
    }
    Ok(())
}

/// `nexa platform capabilities`.
///
/// # Errors
/// Serialisation failures.
pub fn capabilities(format: Format) -> Result<()> {
    let report = Detector::live().detect();
    let rows: Vec<CapabilityRow> = report
        .platform
        .managers
        .iter()
        .filter(|manager| manager.available())
        .map(|manager| CapabilityRow {
            backend: manager.backend.as_str(),
            capabilities: crate::backends::capabilities_for(manager.backend),
        })
        .collect();
    if format.is_json() {
        return output::json(&rows);
    }
    for row in &rows {
        output::line(format!(
            "{}: {}",
            row.backend,
            row.capabilities
                .iter()
                .map(|capability| capability.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(())
}

/// One backend's availability.
#[derive(Debug, Clone, Serialize)]
pub struct BackendRow {
    /// Backend name.
    pub backend: &'static str,
    /// Whether it can be used.
    pub available: bool,
    /// Version, when it answered.
    pub version: Option<String>,
    /// Why it is unavailable.
    pub reason: Option<String>,
}

/// One backend's capabilities.
#[derive(Debug, Clone, Serialize)]
pub struct CapabilityRow {
    /// Backend name.
    pub backend: &'static str,
    /// What it can do.
    pub capabilities: Vec<Capability>,
}

fn render(report: &PlatformReport) {
    let platform = &report.platform;
    output::line(format!("distribution  {}", platform.distribution.summary()));
    if let Some(id) = &platform.distribution.id {
        output::line(format!(
            "id            {id} (family: {})",
            platform.distribution.family
        ));
    }
    if let Some(version) = &platform.distribution.version_id {
        output::line(format!("version       {version}"));
    }
    output::line(format!("architecture  {}", platform.architecture.machine));
    output::line(format!("libc          {}", platform.libc.summary()));
    output::line(format!("init          {}", platform.init));
    output::line(format!(
        "privilege     {}",
        if platform.privilege.is_root {
            "root".to_string()
        } else {
            platform.privilege.elevator.map_or_else(
                || "unprivileged (no sudo/doas found)".to_string(),
                |elevator| format!("unprivileged ({} available)", elevator.program()),
            )
        }
    ));
    output::line(format!(
        "nixos         {}",
        if platform.is_nixos() { "yes" } else { "no" }
    ));
    output::line(format!("container     {:?}", platform.container));
    // System managers only: AppImage is Nexa's own store and is listed by `nexa backend list`, not
    // here, where the line answers "what can manage this operating system".
    let available: Vec<&str> = platform
        .available_system_managers()
        .map(|manager| manager.backend.as_str())
        .collect();
    output::line(format!(
        "backends      {}",
        if available.is_empty() {
            "none".to_string()
        } else {
            available.join(", ")
        }
    ));
    for notice in &report.notices {
        output::note(notice);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn the_json_contract_has_the_documented_top_level_fields() {
        let report = Detector::live().detect();
        let value = serde_json::to_value(&report).unwrap();
        for field in ["platform", "notices"] {
            assert!(value.get(field).is_some(), "missing `{field}`");
        }
        let platform = value.get("platform").expect("platform field");
        for field in [
            "distribution",
            "architecture",
            "libc",
            "init",
            "systemd",
            "privilege",
            "container",
            "managers",
            "has_os_release",
        ] {
            assert!(platform.get(field).is_some(), "missing platform.{field}");
        }
        // Every known backend is present, usable or not.
        let managers = platform["managers"].as_array().unwrap();
        assert_eq!(managers.len(), nexa_platform::BackendId::all().len());
    }
}
