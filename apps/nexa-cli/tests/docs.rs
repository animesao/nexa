//! Documentation consistency.
//!
//! The README and the architecture overview are part of the contract: a reader trusts them to
//! name the current version and every crate. These tests fail when a workspace member is missing
//! from either document, or when the release number in the README drifts from `Cargo.toml`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

fn workspace() -> toml::Value {
    let text = read(&repo_root().join("Cargo.toml"));
    toml::from_str(&text).expect("workspace Cargo.toml is valid TOML")
}

#[test]
fn readme_names_the_workspace_version() {
    let version = workspace()["workspace"]["package"]["version"]
        .as_str()
        .expect("workspace.package.version")
        .to_string();
    let readme = read(&repo_root().join("README.md"));
    let expected = format!("The current release is **{version}**");
    assert!(
        readme.contains(&expected),
        "README.md must say `{expected}`; update it when bumping the workspace version"
    );
}

#[test]
fn every_workspace_crate_is_listed_in_readme_and_overview() {
    let root = repo_root();
    let workspace = workspace();
    let readme = read(&root.join("README.md"));
    let overview = read(&root.join("docs/architecture/overview.md"));
    let members = workspace["workspace"]["members"]
        .as_array()
        .expect("workspace.members is an array");
    assert!(!members.is_empty(), "workspace.members must not be empty");

    for member in members {
        let dir = member.as_str().expect("member path is a string");
        let manifest_text = read(&root.join(dir).join("Cargo.toml"));
        let manifest: toml::Value =
            toml::from_str(&manifest_text).expect("member Cargo.toml is valid TOML");
        let name = manifest["package"]["name"]
            .as_str()
            .expect("package.name is a string");
        let needle = format!("`{name}`");
        assert!(
            readme.contains(&needle),
            "README.md does not mention workspace crate {name}; add it to the status table"
        );
        assert!(
            overview.contains(&needle),
            "docs/architecture/overview.md does not mention workspace crate {name}; add it to the crate table"
        );
    }
}
