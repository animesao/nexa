//! `nexa-build` commands: `init` and `test`.
//!
//! `validate`, `build` and `inspect` are the same code as `nexa publish`, which is why they live
//! in `commands::publish` and not here: an author and an operator run the same checks, and the
//! builder tool never holds keys or writes to a repository.
//!
//! `test` builds the package once, installs it into a throwaway profile with the transaction
//! engine, then removes it. Nothing from the package runs: the check is that install and remove
//! work, not that the program behaves.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use chrono::Utc;
use nexa_manifest::{Manifest, PackageId};
use nexa_publish_core::validate;
use nexa_repository::LocalRegistry;
use nexa_repository::index::{ChannelIndex, PackageEntry, RepositoryIndex, RepositoryKind};
use nexa_resolver::{InstalledState, Plan, Request, Resolver};
use nexa_security::hash::Digest;
use nexa_state::StateStore;
use nexa_transaction::{Engine, Options};

use crate::context::Context;
use crate::output::{self, Format};

/// The nixpkgs revision the generated flake starts from. It is a full 40-character revision, so
/// the generated manifest passes validation; the author replaces it with their own pin.
const TEMPLATE_REVISION: &str = "0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7";

/// `nexa-build init <name>`: write `package.toml` and `flake.nix` into a new directory.
///
/// # Errors
/// An invalid package id, an existing directory, or an unwritable target.
pub fn init(name: &str, directory: Option<&Path>, format: Format) -> Result<()> {
    let id = PackageId::new(name).map_err(|error| anyhow::anyhow!("{error}"))?;
    let target = directory.map_or_else(|| PathBuf::from(name), Path::to_path_buf);
    if target.exists() {
        bail!(
            "{} already exists; init refuses to overwrite it",
            target.display()
        );
    }
    std::fs::create_dir_all(&target)
        .with_context(|| format!("cannot create {}", target.display()))?;
    let manifest_text = manifest_template(&id);
    let flake_text = flake_template(&id);
    // Parse and validate the template before writing it: a template that does not validate
    // would teach the wrong shape to the first package an author creates.
    let manifest = Manifest::from_toml_str(&manifest_text)
        .map_err(|error| anyhow::anyhow!("the init template is invalid: {error}"))?;
    validate(&manifest)
        .map_err(|error| anyhow::anyhow!("the init template is invalid: {error}"))?;
    let manifest_path = target.join("package.toml");
    let flake_path = target.join("flake.nix");
    std::fs::write(&manifest_path, manifest_text)
        .with_context(|| format!("cannot write {}", manifest_path.display()))?;
    std::fs::write(&flake_path, flake_text)
        .with_context(|| format!("cannot write {}", flake_path.display()))?;

    if format.is_json() {
        return output::json(&serde_json::json!({
            "directory": target,
            "manifest": manifest_path,
            "flake": flake_path,
            "id": id.to_string(),
            "next": format!("edit {} and pin your flake revision, then run `nexa-build build`", manifest_path.display()),
        }));
    }
    output::line(format!("created package `{}` in {}", id, target.display()));
    output::note(
        "the flake points at the example nixpkgs revision; pin your own before publishing",
    );
    Ok(())
}

/// `nexa-build test`: install into a throwaway profile, then remove it again.
///
/// The registry, the state database and the profile all live in one temporary directory, which
/// is deleted when the command returns. The real profile and the real state store are never
/// touched.
///
/// # Errors
/// A manifest that does not parse or does not pass publication validation, a system the manifest
/// does not list, resolution errors, and any backend failure. A failed install or remove is
/// returned as an error, never reported as a pass.
pub async fn test_cmd(ctx: &Context, manifest_path: &Path, format: Format) -> Result<()> {
    let text = std::fs::read_to_string(manifest_path)
        .with_context(|| format!("cannot read {}", manifest_path.display()))?;
    let manifest = Manifest::from_toml_str(&text).map_err(|error| {
        anyhow::anyhow!(
            "{} is not a valid package.toml: {error}",
            manifest_path.display()
        )
    })?;
    validate(&manifest).map_err(|error| anyhow::anyhow!("{error}"))?;

    let system = ctx.system();
    if !manifest.compatibility.systems.iter().any(|s| s == &system) {
        bail!("the manifest does not list this machine's system ({system}); test refused");
    }

    let dir = tempfile::tempdir().context("cannot create a temporary directory")?;
    let repo_root = dir.path().join("repo");
    let state_root = dir.path().join("state");
    let home = dir.path().join("home");
    std::fs::create_dir_all(&repo_root)
        .with_context(|| format!("cannot create {}", repo_root.display()))?;
    std::fs::create_dir_all(state_root.join("profiles"))
        .with_context(|| format!("cannot create {}", state_root.display()))?;
    std::fs::create_dir_all(&home).with_context(|| format!("cannot create {}", home.display()))?;

    let channel = manifest.repository.channel;
    let id = manifest.package.id.to_string();
    let version = manifest.package.version.clone();

    // Write a one-package local registry: the same shapes `nexa publish` writes, so `test`
    // exercises the real digest check and the real resolver, not a mock.
    let relative = format!("{}/{id}/{version}/package.toml", channel.as_str());
    let package_path = repo_root.join(&relative);
    if let Some(parent) = package_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    std::fs::write(&package_path, &text)
        .with_context(|| format!("cannot write {}", package_path.display()))?;

    let entry = PackageEntry {
        id: id.clone(),
        version: version.clone(),
        systems: manifest.compatibility.systems.clone(),
        manifest_sha256: Digest::sha256(text.as_bytes()).to_string(),
        manifest_path: relative,
        artefact_path: None,
        artefact_sha256: None,
        artefact_size: None,
        summary: Some(manifest.package.description.clone()),
        extra: BTreeMap::new(),
        published_at: Some(Utc::now()),
    };
    let index = ChannelIndex {
        format: 1,
        repository: "nexa-build-test".into(),
        channel,
        generated_at: Utc::now(),
        packages: vec![entry],
        signature: None,
    };
    let descriptor = RepositoryIndex {
        format: 1,
        id: "nexa-build-test".into(),
        name: "Nexa build test".into(),
        kind: RepositoryKind::Local,
        base_url: "https://example.invalid/nexa-build-test/".into(),
        channels: vec![channel],
        trusted_keyids: Vec::new(),
        generated_at: Utc::now(),
    };
    std::fs::write(
        repo_root.join("repository.json"),
        serde_json::to_string_pretty(&descriptor)
            .context("cannot serialise the test descriptor")?,
    )
    .context("cannot write the test descriptor")?;
    let channel_dir = repo_root.join(channel.as_str());
    std::fs::create_dir_all(&channel_dir)
        .with_context(|| format!("cannot create {}", channel_dir.display()))?;
    std::fs::write(
        channel_dir.join("index.json"),
        serde_json::to_string_pretty(&index).context("cannot serialise the test index")?,
    )
    .context("cannot write the test index")?;

    let registry = LocalRegistry::open(&repo_root).context("cannot open the throwaway registry")?;
    let layout = nexa_profiles::ProfileLayout::new(&home, &state_root);
    let profile_path = layout
        .user_profile("build-test")
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let profile = nexa_backend::ProfileRef::new(profile_path, nexa_backend::model::Scope::User);
    let state =
        StateStore::open(layout.database()).context("cannot open the throwaway state store")?;

    let resolver = Resolver::new(&registry, channel, &system, false);
    let plan = resolver
        .plan(&[Request::new(id.clone())], &InstalledState::default())
        .context("resolution failed")?;
    let engine = Engine::new(ctx.backend(), &state, profile, &registry);
    let installed = engine
        .apply(&plan, &Options::apply(), &Progress)
        .await
        .context("test install failed; the temporary profile is discarded")?;

    let removal = Plan::removals(channel, &system, vec![(id.clone(), version.clone())]);
    let removed = engine
        .apply(&removal, &Options::apply(), &Progress)
        .await
        .context("test remove failed; the temporary profile is discarded")?;

    if format.is_json() {
        return output::json(&serde_json::json!({
            "id": id,
            "version": version.to_string(),
            "install_generation": installed.generation_after,
            "remove_generation": removed.generation_after,
            "passed": true,
        }));
    }
    output::line(format!(
        "test passed: {id} {version} was installed and removed"
    ));
    output::note("the temporary profile, state store and registry were discarded");
    Ok(())
}

/// Forwards backend progress to stderr, so stdout stays machine-readable.
struct Progress;

impl nexa_backend::model::ProgressSink for Progress {
    fn emit(&self, event: nexa_backend::model::ProgressEvent) {
        if let nexa_backend::model::ProgressEvent::Stage { message, .. } = event {
            output::note(message);
        }
    }
}

/// The Nix attribute name for a package id.
///
/// A package id may contain hyphens and start with a digit, while a Nix attribute path uses
/// underscore-separated identifiers. The manifest and the generated flake must use the same
/// name, or `nexa-build build` asks for an attribute the flake does not define.
fn nix_attribute(id: &PackageId) -> String {
    let mut attribute = id.as_str().replace('-', "_");
    if attribute.starts_with(|c: char| c.is_ascii_digit()) {
        attribute.insert(0, '_');
    }
    attribute
}

fn manifest_template(id: &PackageId) -> String {
    let attribute = nix_attribute(id);
    format!(
        r#"schema = 1

[package]
id = "{id}"
name = "{id}"
version = "0.1.0"
description = "A short description of {id}."
license = "MIT"

[compatibility]
systems = ["x86_64-linux", "aarch64-linux"]

[repository]
channel = "testing"

[build]
backend = "nix"
flake = "github:NixOS/nixpkgs/{TEMPLATE_REVISION}"
attribute = "{attribute}"

[metadata]
maintainer = "Your Name <you@example.com>"
categories = ["development"]
definition_license = "MIT"
"#
    )
}

fn flake_template(id: &PackageId) -> String {
    let attribute = nix_attribute(id);
    format!(
        r#"{{
  description = "{id} - a Nexa package";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/{TEMPLATE_REVISION}";

  outputs = {{ nixpkgs, ... }}:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
    in {{
      packages = forAllSystems (system:
        let pkgs = nixpkgs.legacyPackages.${{system}};
        in {{
          {attribute} = pkgs.stdenv.mkDerivation {{
            pname = "{id}";
            version = "0.1.0";
            src = ./.;
            buildPhase = ''
              # build {id} here
            '';
            installPhase = ''
              mkdir -p $out/bin
              # install $out/bin/{id} here
            '';
          }};
        }});
    }};
}}
"#
    )
}
