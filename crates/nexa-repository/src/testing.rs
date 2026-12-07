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

        Self { dir }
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
