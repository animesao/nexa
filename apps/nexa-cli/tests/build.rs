//! `nexa-build` end to end: init -> validate -> inspect on a generated package.
//!
//! These tests never run `nix`: `init` writes files, `validate` reads them, and `inspect`
//! reports the manifest with no build record yet. `test` needs a real backend and belongs to a
//! machine with one.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::Path;
use std::process::{Command, Output};

fn run_build(args: &[&str], cwd: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_nexa-build"))
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("nexa-build runs")
}

#[test]
fn init_writes_a_manifest_that_validates_and_inspects() {
    let dir = tempfile::tempdir().unwrap();
    let init = run_build(&["init", "hello-world"], dir.path());
    assert!(
        init.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&init.stdout),
        String::from_utf8_lossy(&init.stderr)
    );

    let package_dir = dir.path().join("hello-world");
    let manifest = package_dir.join("package.toml");
    assert!(manifest.is_file(), "{} must exist", manifest.display());
    assert!(package_dir.join("flake.nix").is_file());

    let validate = run_build(&["validate"], &package_dir);
    assert!(
        validate.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&validate.stdout),
        String::from_utf8_lossy(&validate.stderr)
    );

    let inspect = run_build(&["--json", "inspect"], &package_dir);
    assert!(
        inspect.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&inspect.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&inspect.stdout).unwrap();
    assert_eq!(value["id"], "hello-world");
    assert_eq!(value["publishable"], true);
    assert_eq!(value["build"]["state"], "absent");
    assert_eq!(value["outputs"], serde_json::json!([]));
}

#[test]
fn init_refuses_an_existing_directory_and_a_reserved_id() {
    let dir = tempfile::tempdir().unwrap();
    let first = run_build(&["init", "hello-world"], dir.path());
    assert!(first.status.success());

    let existing = run_build(&["init", "hello-world"], dir.path());
    assert!(
        !existing.status.success(),
        "init must not overwrite an existing directory"
    );

    let reserved = run_build(&["init", "nexa"], dir.path());
    assert!(
        !reserved.status.success(),
        "`nexa` is a reserved package id"
    );
    assert!(
        !dir.path().join("nexa").exists(),
        "a refused id must not create a directory"
    );
}
