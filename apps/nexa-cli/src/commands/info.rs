//! `nexa info <package>` - show a package manifest.
//!
//! Read through the schema-2 view, the same one the router and `install` use. A manifest whose only
//! variants are `native`/`flatpak`/`snap` has no `[build]` at all, so a schema-1 reader cannot even
//! parse it — `info` would fail on exactly the packages the native path installs.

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
    /// Pinned flake reference, when the package has a `[build]` recipe.
    pub flake: Option<String>,
    /// Nix attribute path, when the package has a `[build]` recipe.
    pub attribute: Option<String>,
    /// Variants as the manifest declares them: `(name, kind, identifier)`.
    pub variants: Vec<(String, String, String)>,
    /// Maintainer.
    pub maintainer: String,
    /// Categories.
    pub categories: Vec<String>,
    /// Home page, if declared.
    pub homepage: Option<String>,
    /// SHA-256 of the manifest as served.
    pub manifest_sha256: String,
    /// Where `nexa install` would send this package on this machine, or why it would refuse.
    ///
    /// Computed by the same router `install` uses, never guessed, so the two cannot disagree.
    pub route: String,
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
    let wanted_channel = match channel {
        Some(raw) => Some(
            nexa_manifest::Channel::parse(raw)
                .ok_or_else(|| anyhow::anyhow!("unknown channel `{raw}`"))?,
        ),
        None => None,
    };

    let mut candidates: Vec<(nexa_manifest::Channel, _)> = registry.versions(id);
    match wanted_channel {
        Some(channel) => candidates.retain(|(current, _)| *current == channel),
        // Without `--channel`, `info` describes what this machine would actually get: the
        // configured channel, falling back to the others only when resolution is allowed to.
        None => {
            let configured = ctx.config().channel;
            candidates.retain(|(current, _)| *current == configured);
        }
    }
    if let Some(version) = version {
        let wanted: semver::Version = version
            .parse()
            .map_err(|error| anyhow::anyhow!("`{version}` is not a semantic version: {error}"))?;
        candidates.retain(|(_, entry)| entry.version == wanted);
    }
    let system = ctx.system();
    // Prefer a version that supports this machine, exactly as the resolver does; only if none
    // does is the newest shown, with a warning.
    let chosen = candidates
        .iter()
        .find(|(_, entry)| entry.systems.iter().any(|supported| supported == &system))
        .or_else(|| candidates.first());
    let Some((channel, entry)) = chosen else {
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
    // The schema-2 reader shares one digest-verified path with `manifest`, and it is the only
    // reader that can parse a package with no `[build]` — which is every package that installs
    // through a manager.
    let manifest = registry.manifest_v2(&entry)?;

    let mut info = Info {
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
        flake: manifest.build.as_ref().map(|build| build.flake.raw.clone()),
        attribute: manifest.build.as_ref().map(|build| build.attribute.clone()),
        variants: manifest
            .all_variants()
            .iter()
            .map(|variant| {
                (
                    variant.name.clone(),
                    variant.source.kind.to_string(),
                    variant
                        .source
                        .id
                        .clone()
                        .or_else(|| variant.source.package.clone())
                        .unwrap_or_else(|| "-".to_string()),
                )
            })
            .collect(),
        maintainer: manifest.metadata.maintainer.clone(),
        categories: manifest
            .metadata
            .categories
            .iter()
            .map(ToString::to_string)
            .collect(),
        homepage: manifest.package.homepage.clone(),
        manifest_sha256: entry.manifest_sha256,
        route: String::new(),
    };

    info.route = crate::native::describe_route(ctx, &crate::platform_report(), &info.id);

    if !info.systems.iter().any(|supported| supported == &system) {
        output::warn(format!(
            "`{id}` does not list this system ({}); supported: {}",
            system,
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
    output::line(format!("  installs    {}", info.route));
    match (&info.flake, &info.attribute) {
        (Some(flake), Some(attribute)) => {
            output::line(format!("  build       {flake}#{attribute}"));
        }
        _ => output::line("  build       none: no `[build]` recipe, the variants are enough"),
    }
    if info.variants.len() > 1 {
        output::line("  variants");
        for (name, kind, identifier) in &info.variants {
            output::line(format!("    {name:<10} {kind:<8} {identifier}"));
        }
    }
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
