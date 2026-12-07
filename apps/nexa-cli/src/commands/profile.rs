//! `nexa profile list` / `nexa profile show`.

use anyhow::Result;
use nexa_profiles::ProfileManager;
use serde::Serialize;

use crate::context::Context;
use crate::output::{self, Format};

/// One profile directory entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// Profile name.
    pub name: String,
    /// Profile path.
    pub path: String,
    /// Whether the backend knows it.
    pub exists: bool,
    /// Packages it contains.
    pub packages: usize,
    /// Active generation.
    pub generation: Option<u64>,
}

/// List profiles present on disk.
///
/// # Errors
/// I/O failures reading the profile directory, or a state/backend failure.
pub async fn list(ctx: &Context, format: Format) -> Result<()> {
    let dir = ctx.paths().layout().user_profile_dir();
    let manager = ProfileManager::new(ctx.backend(), ctx.state(), ctx.paths().layout());
    let mut entries = Vec::new();
    match std::fs::read_dir(&dir) {
        Ok(read) => {
            for item in read {
                let item = item?;
                // A profile is a symlink to a store path, so the entry's own type says
                // "symlink"; follow it (or accept a dangling link, which is what a profile
                // looks like after the store was garbage-collected) and skip everything else.
                let is_profile = match item.metadata() {
                    Ok(metadata) => metadata.is_dir(),
                    Err(_) => item.file_type().is_ok_and(|kind| kind.is_symlink()),
                };
                if !is_profile {
                    continue;
                }
                let Some(name) = item.file_name().to_str().map(ToString::to_string) else {
                    continue;
                };
                let profile = ctx.user_profile(&name)?;
                let status = manager.status(&profile).await?;
                entries.push(Entry {
                    name,
                    path: status.path,
                    exists: status.exists,
                    packages: status.packages.len(),
                    generation: status.current_generation,
                });
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            output::note(format!("no profiles yet (looked in {})", dir.display()));
        }
        Err(error) => return Err(error.into()),
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));

    if format.is_json() {
        return output::json(&entries);
    }
    if entries.is_empty() {
        return Ok(());
    }
    for entry in &entries {
        let generation = entry
            .generation
            .map_or_else(|| "-".to_string(), |g| g.to_string());
        output::line(format!(
            "{:<16} gen {:<4} {:>3} package(s)  {}",
            entry.name, generation, entry.packages, entry.path
        ));
    }
    Ok(())
}

/// Show one profile in detail.
///
/// # Errors
/// Invalid profile name, backend and state failures.
pub async fn show(ctx: &Context, name: &str, format: Format) -> Result<()> {
    let profile = ctx.user_profile(name)?;
    let manager = ProfileManager::new(ctx.backend(), ctx.state(), ctx.paths().layout());
    let status = manager.status(&profile).await?;
    let drift = manager.reconcile(&profile).await?;

    if format.is_json() {
        return output::json(&serde_json::json!({
            "name": name,
            "path": status.path,
            "exists": status.exists,
            "generation": status.current_generation,
            "packages": status.packages.iter().map(|package| package.name.clone()).collect::<Vec<_>>(),
            "generations": status.generations.iter().map(|generation| serde_json::json!({
                "number": generation.number,
                "current": generation.current,
            })).collect::<Vec<_>>(),
            "drift": drift.drift.iter().map(nexa_profiles::Drift::describe).collect::<Vec<_>>(),
        }));
    }
    output::line(format!("profile   {name}"));
    output::line(format!("path      {}", status.path));
    if !status.exists {
        output::note("the backend does not know this profile yet");
        return Ok(());
    }
    output::line(format!(
        "generation {} of {}",
        status
            .current_generation
            .map_or_else(|| "-".to_string(), |g| g.to_string()),
        status.generations.len()
    ));
    output::line(format!("packages  {}", status.packages.len()));
    for package in &status.packages {
        output::line(format!("  {}", package.name));
    }
    if !drift.is_clean() {
        output::line("drift");
        for item in &drift.drift {
            output::line(format!("  {}", item.describe()));
        }
    }
    Ok(())
}
