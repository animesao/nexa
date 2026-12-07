//! `nexa info <package>` - show a package manifest.

use anyhow::{Result, bail};
use serde::Serialize;

use crate::context::Context;
use crate::output::{self, Format};

/// The detail view of one package version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Info {
    /// Package id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Version.
    pub version: String,
    /// Summary.
    pub description: String,
    /// SPDX licence.
    pub license: String,
    /// Systems.
    pub systems: Vec<String>,
    /// Channel the entry lives on.
    pub channel: String,
    /// Repository id.
    pub repository: String,
    /// Runtime/dependency edges as `(id, kind, requirement)`.
    pub dependencies: Vec<(String, String, Option<String>)>,
    /// Pinned flake reference.
    pub flake: String,
    /// Nix attribute path.
    pub attribute: String,
    /// Maintainer.
    pub maintainer: String,
    /// Categories.
    pub categories: Vec<String>,
    /// Home page, if declared.
    pub homepage: Option<String>,
    /// SHA-256 of the manifest as served.
    pub manifest_sha256: String,
}

/// Run the command.
///
/// # Errors
/// Unknown package, unsupported system, invalid manifest, missing registry.
pub fn run(
    ctx: &Context,
    id: &str,
    version: Option<&str>,
    channel: Option<&str>,
    format: Format,
) -> Result<()> {
    let registry = ctx.registry()?;
    let system = ctx.system();
    let wanted_channel = match channel {
        Some(raw) => Some(
            nexa_manifest::Channel::parse(raw)
                .ok_or_else(|| anyhow::anyhow!("unknown channel `{raw}`"))?,
        ),
        None => None,
    };

    let mut candidates: Vec<(nexa_manifest::Channel, _)> = registry.versions(id);
    if let Some(channel) = wanted_channel {
        candidates.retain(|(current, _)| *current == channel);
    }
    if let Some(version) = version {
        let wanted: semver::Version = version
            .parse()
            .map_err(|error| anyhow::anyhow!("`{version}` is not a semantic version: {error}"))?;
        candidates.retain(|(_, entry)| entry.version == wanted);
    }
    let Some((channel, entry)) = candidates.first() else {
        bail!(
            "no package `{id}`{} in {}",
            match version {
                Some(version) => format!(" {version}"),
                None => String::new(),
            },
            registry.descriptor().id
        );
    };
    let entry = (*entry).clone();
    let channel = *channel;
    let manifest = registry.manifest(&entry)?;

    let info = Info {
        id: manifest.package.id.to_string(),
        name: manifest.package.name.clone(),
        version: manifest.package.version.to_string(),
        description: manifest.package.description.clone(),
        license: manifest.package.license.to_string(),
        systems: manifest.compatibility.systems.clone(),
        channel: channel.to_string(),
        repository: registry.descriptor().id.clone(),
        dependencies: manifest
            .dependencies
            .iter()
            .map(|dependency| {
                (
                    dependency.id.to_string(),
                    dependency.kind.to_string(),
                    dependency.version.clone(),
                )
            })
            .collect(),
        flake: manifest.build.flake.raw.clone(),
        attribute: manifest.build.attribute.clone(),
        maintainer: manifest.metadata.maintainer.clone(),
        categories: manifest
            .metadata
            .categories
            .iter()
            .map(ToString::to_string)
            .collect(),
        homepage: manifest.package.homepage.clone(),
        manifest_sha256: entry.manifest_sha256.clone(),
    };

    if !info.systems.iter().any(|system| system == &system_of(ctx)) {
        output::warn(format!(
            "`{id}` does not list this system ({}); supported: {}",
            system_of(ctx),
            info.systems.join(", ")
        ));
    }

    if format.is_json() {
        return output::json(&info);
    }
    output::line(format!(
        "{} {}  ({})",
        info.name, info.version, info.channel
    ));
    output::line(format!("  id          {}", info.id));
    output::line(format!("  summary     {}", info.description));
    output::line(format!("  licence     {}", info.license));
    output::line(format!("  systems     {}", info.systems.join(", ")));
    output::line(format!("  build       {}#{}", info.flake, info.attribute));
    output::line(format!("  maintainer  {}", info.maintainer));
    if !info.categories.is_empty() {
        output::line(format!("  categories  {}", info.categories.join(", ")));
    }
    if let Some(homepage) = &info.homepage {
        output::line(format!("  homepage    {homepage}"));
    }
    if !info.dependencies.is_empty() {
        output::line("  dependencies");
        for (id, kind, requirement) in &info.dependencies {
            output::line(format!(
                "    {id:<24} {kind:<8} {}",
                requirement.as_deref().unwrap_or("*")
            ));
        }
    }
    Ok(())
}

fn system_of(ctx: &Context) -> String {
    ctx.system()
}
