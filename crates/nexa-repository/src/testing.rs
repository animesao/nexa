//! Test helpers: a fixture repository generated on disk.

// Fixture construction is test-only code; a panic here means the test setup is broken.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::literal_string_with_formatting_args,
    clippy::default_trait_access
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::Utc;
use nexa_manifest::Channel;
use nexa_security::hash::Digest;

use crate::index::{ChannelIndex, PackageEntry, RepositoryIndex, RepositoryKind};

const FIREFOX: &str = r#"schema = 1

[package]
id = "firefox"
name = "Mozilla Firefox"
version = "{version}"
description = "Mozilla Firefox web browser"
license = "MPL-2.0"
homepage = "https://www.mozilla.org/firefox/"

[compatibility]
systems = ["x86_64-linux", "aarch64-linux"]

[repository]
channel = "{channel}"

[build]
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "firefox"

[metadata]
maintainer = "Nexa Test"
categories = ["browser"]
"#;

const HELLO: &str = r#"schema = 1

[package]
id = "hello"
name = "Hello"
version = "1.0.0"
description = "Prints a greeting."
license = "MIT"

[compatibility]
systems = ["x86_64-linux"]

[repository]
channel = "stable"

[build]
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "hello"

[metadata]
maintainer = "Nexa Test"
categories = ["development"]
"#;

/// A throwaway repository in a temporary directory.
#[derive(Debug)]
pub struct FixtureRepo {
    dir: tempfile::TempDir,
    indexes: std::sync::Mutex<BTreeMap<Channel, ChannelIndex>>,
}

impl Default for FixtureRepo {
    fn default() -> Self {
        Self::new()
    }
}

impl FixtureRepo {
    /// Materialise a two-channel repository with `firefox` (stable + testing) and `hello`.
    #[must_use]
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("temporary directory");
        let root = dir.path();

        let mut stable = ChannelIndex {
            format: 1,
            repository: "nexa-official".into(),
            channel: Channel::Stable,
            generated_at: Utc::now(),
            packages: Vec::new(),
            signature: None,
        };
        let mut testing = ChannelIndex {
            channel: Channel::Testing,
            ..stable.clone()
        };

        stable
            .packages
            .push(write_package(root, "firefox", "128.0.0", "stable", FIREFOX));
        stable
            .packages
            .push(write_package(root, "hello", "1.0.0", "stable", HELLO));
        testing.packages.push(write_package(
            root, "firefox", "129.0.0", "testing", FIREFOX,
        ));

        let descriptor = RepositoryIndex {
            format: 1,
            id: "nexa-official".into(),
            name: "Nexa Official".into(),
            kind: RepositoryKind::Official,
            base_url: "https://packages.nexa.example/".into(),
            channels: vec![Channel::Stable, Channel::Testing],
            trusted_keyids: Vec::new(),
            generated_at: Utc::now(),
        };
        std::fs::write(
            root.join("repository.json"),
            serde_json::to_string_pretty(&descriptor).expect("serialise descriptor"),
        )
        .expect("write descriptor");

        for index in [&stable, &testing] {
            let channel_dir = root.join(index.channel.as_str());
            std::fs::create_dir_all(&channel_dir).expect("channel dir");
            std::fs::write(
                channel_dir.join("index.json"),
                serde_json::to_string_pretty(index).expect("serialise index"),
            )
            .expect("write index");
        }
        std::fs::write(root.join("stable").join("README.md"), "fixture\n").ok();

        let indexes = std::sync::Mutex::new(BTreeMap::from([
            (Channel::Stable, stable),
            (Channel::Testing, testing),
        ]));
        Self { dir, indexes }
    }

    /// The repository root.
    #[must_use]
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Path of a file inside the repository.
    #[must_use]
    pub fn file(&self, relative: &str) -> PathBuf {
        self.path().join(relative)
    }
}

fn write_package(
    root: &Path,
    id: &str,
    version: &str,
    channel: &str,
    template: &str,
) -> PackageEntry {
    let text = template
        .replace("{version}", version)
        .replace("{channel}", channel);
    let relative = format!("{channel}/{id}/{version}/package.toml");
    let path = root.join(&relative);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("package dir");
    std::fs::write(&path, &text).expect("write manifest");

    let summary = text
        .lines()
        .find(|line| line.starts_with("description = "))
        .map(|line| {
            line.trim_start_matches("description = \"")
                .trim_end_matches('"')
                .to_string()
        });

    PackageEntry {
        id: id.to_string(),
        version: version.parse().expect("semver"),
        systems: vec!["x86_64-linux".into(), "aarch64-linux".into()],
        manifest_sha256: Digest::sha256(text.as_bytes()).to_string(),
        manifest_path: relative,
        artefact_path: None,
        artefact_sha256: None,
        artefact_size: None,
        summary,
        extra: BTreeMap::new(),
        published_at: Some(Utc::now()),
    }
}

/// Append a manifest to the fixture repository and refresh both indexes.
///
/// The fixture is the shared contract test bed for the resolver and transaction tests, so
/// this helper is part of the (doc-hidden) public surface of the crate.
pub fn write_manifest(
    repo: &FixtureRepo,
    id: &str,
    version: &str,
    channel: &str,
    systems: &[&str],
    dependencies: &[(&str, nexa_manifest::DependencyKind, Option<&str>)],
    conflicts: &[(&str, nexa_manifest::DependencyKind, Option<&str>)],
) {
    write_manifest_inner(
        repo,
        id,
        version,
        channel,
        systems,
        dependencies,
        conflicts,
        None,
    );
}

/// Append a manifest with an explicit build flake (used to test reproducibility checks).
pub fn write_manifest_with_flake(repo: &FixtureRepo, id: &str, version: &str, flake: &str) {
    write_manifest_inner(
        repo,
        id,
        version,
        "stable",
        &["x86_64-linux"],
        &[],
        &[],
        Some(flake),
    );
}

#[allow(clippy::too_many_arguments)]
fn write_manifest_inner(
    repo: &FixtureRepo,
    id: &str,
    version: &str,
    channel: &str,
    systems: &[&str],
    dependencies: &[(&str, nexa_manifest::DependencyKind, Option<&str>)],
    conflicts: &[(&str, nexa_manifest::DependencyKind, Option<&str>)],
    flake: Option<&str>,
) {
    use nexa_manifest::DependencyKind;

    let flake = flake.map_or(
        "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7".to_string(),
        ToString::to_string,
    );
    // Nix attribute paths use underscores, package ids use hyphens.
    let attribute = id.replace('-', "_");
    let systems_toml = systems
        .iter()
        .map(|s| format!("\"{s}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = format!(
        r#"schema = 1

[package]
id = "{id}"
name = "{id}"
version = "{version}"
description = "Fixture package {id}"
license = "MIT"

[compatibility]
systems = [{systems_toml}]

[repository]
channel = "{channel}"

[build]
flake = "{flake}"
attribute = "{attribute}"

[metadata]
maintainer = "Nexa Test"
categories = ["development"]
"#
    );
    // Emit dependency tables *before* [metadata]: TOML keys after a table header belong to
    // that table, so appending them at the end would put them under [metadata].
    let metadata_header = text.find("[metadata]").unwrap_or(text.len());
    let mut dependency_tables = String::new();
    for (dep_id, kind, requirement) in dependencies.iter().chain(conflicts.iter()) {
        let kind = match kind {
            DependencyKind::Runtime => "runtime",
            DependencyKind::Build => "build",
            DependencyKind::Optional => "optional",
            DependencyKind::Conflict => "conflict",
        };
        let mut table = format!("[[dependencies]]\nid = \"{dep_id}\"\nkind = \"{kind}\"\n");
        if let Some(requirement) = requirement {
            table.push_str(&format!("version = \"{requirement}\"\n"));
        }
        table.push('\n');
        dependency_tables.push_str(&table);
    }
    text.insert_str(metadata_header, &dependency_tables);

    let relative = format!("{channel}/{id}/{version}/package.toml");
    let path = root.join(&relative);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("package dir");
    std::fs::write(&path, &text).expect("write manifest");

    let summary = text
        .lines()
        .find(|line| line.starts_with("description = "))
        .map(|line| {
            line.trim_start_matches("description = \"")
                .trim_end_matches('"')
                .to_string()
        });

    PackageEntry {
        id: id.to_string(),
        version: version.parse().expect("semver"),
        systems: vec!["x86_64-linux".into(), "aarch64-linux".into()],
        manifest_sha256: Digest::sha256(text.as_bytes()).to_string(),
        manifest_path: relative,
        artefact_path: None,
        artefact_sha256: None,
        artefact_size: None,
        summary,
        extra: BTreeMap::new(),
        published_at: Some(Utc::now()),
    }
}

/// Append a manifest to the fixture repository and refresh both indexes.
///
/// The fixture is the shared contract test bed for the resolver and transaction tests, so
/// this helper is part of the (doc-hidden) public surface of the crate.
pub fn write_manifest(
    repo: &FixtureRepo,
    id: &str,
    version: &str,
    channel: &str,
    systems: &[&str],
    dependencies: &[(&str, nexa_manifest::DependencyKind, Option<&str>)],
    conflicts: &[(&str, nexa_manifest::DependencyKind, Option<&str>)],
) {
    write_manifest_inner(
        repo,
        id,
        version,
        channel,
        systems,
        dependencies,
        conflicts,
        None,
    );
}

/// Append a manifest with an explicit build flake (used to test reproducibility checks).
pub fn write_manifest_with_flake(repo: &FixtureRepo, id: &str, version: &str, flake: &str) {
    write_manifest_inner(
        repo,
        id,
        version,
        "stable",
        &["x86_64-linux"],
        &[],
        &[],
        Some(flake),
    );
}

#[allow(clippy::too_many_arguments)]
fn write_manifest_inner(
    repo: &FixtureRepo,
    id: &str,
    version: &str,
    channel: &str,
    systems: &[&str],
    dependencies: &[(&str, nexa_manifest::DependencyKind, Option<&str>)],
    conflicts: &[(&str, nexa_manifest::DependencyKind, Option<&str>)],
    flake: Option<&str>,
) {
    use nexa_manifest::DependencyKind;

    let flake = flake.map_or(
        "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7".to_string(),
        ToString::to_string,
    );
    // Nix attribute paths use underscores, package ids use hyphens.
    let attribute = id.replace('-', "_");
    let systems_toml = systems
        .iter()
        .map(|s| format!("\"{s}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = format!(
        r#"schema = 1

[package]
id = "{id}"
name = "{id}"
version = "{version}"
description = "Fixture package {id}"
license = "MIT"

[compatibility]
systems = [{systems_toml}]

[repository]
channel = "{channel}"

[build]
flake = "{flake}"
attribute = "{attribute}"

[metadata]
maintainer = "Nexa Test"
categories = ["development"]
"#
    );
    for (dep_id, kind, requirement) in dependencies.iter().chain(conflicts.iter()) {
        let kind = match kind {
            DependencyKind::Runtime => "runtime",
            DependencyKind::Build => "build",
            DependencyKind::Optional => "optional",
            DependencyKind::Conflict => "conflict",
        };
        text.push_str(&format!(
            "\n[[dependencies]]\nid = \"{dep_id}\"\nkind = \"{kind}\"\n"
        ));
        if let Some(requirement) = requirement {
            text.push_str(&format!("version = \"{requirement}\"\n"));
        }
    }

    let relative = format!("{channel}/{id}/{version}/package.toml");
    let path = repo.file(&relative);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("package dir");
    std::fs::write(&path, &text).expect("write manifest");

    let entry = PackageEntry {
        id: id.to_string(),
        version: version.parse().expect("semver"),
        systems: systems.iter().map(ToString::to_string).collect(),
        manifest_sha256: Digest::sha256(text.as_bytes()).to_string(),
        manifest_path: relative,
        artefact_path: None,
        artefact_sha256: None,
        artefact_size: None,
        summary: Some(format!("Fixture package {id}")),
        extra: BTreeMap::new(),
        published_at: Some(Utc::now()),
    };
    repo.append_entry(Channel::parse(channel).expect("known channel"), entry);
}

impl FixtureRepo {
    /// Append an entry to a channel index and rewrite all index files.
    pub fn append_entry(&self, channel: Channel, entry: PackageEntry) {
        let mut indexes = self
            .indexes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(index) = indexes.get_mut(&channel) {
            index
                .packages
                .retain(|existing| !(existing.id == entry.id && existing.version == entry.version));
            index.packages.push(entry);
        }
        for (channel, index) in indexes.iter() {
            let channel_dir = self.path().join(channel.as_str());
            std::fs::create_dir_all(&channel_dir).expect("channel dir");
            std::fs::write(
                channel_dir.join("index.json"),
                serde_json::to_string_pretty(index).expect("serialise index"),
            )
            .expect("write index");
        }
    }

    /// Rewrite index files from the in-memory state.
    pub fn rebuild_indexes(&self) {
        let indexes = self
            .indexes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (channel, index) in indexes.iter() {
            std::fs::write(
                self.path().join(channel.as_str()).join("index.json"),
                serde_json::to_string_pretty(index).expect("serialise index"),
            )
            .expect("write index");
        }
    }
}
