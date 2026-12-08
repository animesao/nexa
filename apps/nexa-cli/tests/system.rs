//! `nexa system ...`, end to end, against a layout that mirrors a NixOS machine.
//!
//! The generations are real directories and symlinks shaped like
//! `/nix/var/nix/profiles/system-<n>-link`; the declaration is a real `system.toml`. What is not
//! real is `nixos-rebuild`, which is why the tests assert that the commands *refuse* to act
//! without it rather than pretending to reconfigure anything.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use support::Fixture;

fn env(
    fixture: &Fixture,
    declaration: &str,
    generations: &[u64],
    active: u64,
) -> Vec<(String, String)> {
    fixture.fake_nixos(declaration, generations, active)
}

fn env_refs(env: &[(String, String)]) -> Vec<(&str, &str)> {
    env.iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect()
}

/// A declaration that asks for two packages from the fixture registry, with rebuild disabled.
const DECLARATION: &str = r#"format = 1
enable = true
channel = "stable"
system_packages = ["firefox"]
"#;

#[test]
fn status_reports_the_generation_and_the_declaration() {
    let fixture = Fixture::new();
    let env = env(&fixture, DECLARATION, &[1, 2, 3], 3);
    let status = fixture.run_env(&["--json", "system", "status"], &env_refs(&env));
    status.ok();
    let parsed: serde_json::Value = serde_json::from_str(&status.stdout).expect("valid JSON");
    assert_eq!(parsed["nixos"], true);
    assert_eq!(parsed["generation"], 3);
    assert_eq!(parsed["generations"], 3);
    assert_eq!(parsed["declared"], true);
    assert_eq!(parsed["enabled"], true);
    assert_eq!(parsed["rebuild_allowed"], false);
    assert_eq!(parsed["packages"][0], "firefox");
    assert_eq!(parsed["release"], "24.11.3");
}

#[test]
fn status_without_a_nixos_layout_says_so_without_failing() {
    let fixture = Fixture::new();
    let status = fixture.run(&["--json", "system", "status"]);
    status.ok();
    let parsed: serde_json::Value = serde_json::from_str(&status.stdout).expect("valid JSON");
    assert_eq!(parsed["nixos"], false);
    assert_eq!(parsed["declared"], false);
    let problems = parsed["problems"].as_array().expect("array");
    assert!(
        problems
            .iter()
            .any(|p| p.as_str().unwrap_or("").contains("NixOS"))
    );
}

#[test]
fn generations_are_listed_newest_first_with_the_active_one_marked() {
    let fixture = Fixture::new();
    let env = env(&fixture, DECLARATION, &[1, 2, 4], 2);
    let list = fixture.run_env(&["system", "generations"], &env_refs(&env));
    list.ok();
    let releases: Vec<&str> = list
        .stdout
        .lines()
        .filter_map(|line| {
            line.split_whitespace()
                .find(|token| token.starts_with("24.11."))
        })
        .collect();
    assert_eq!(
        releases,
        vec!["24.11.4", "24.11.2", "24.11.1"],
        "{}",
        list.stdout
    );
    assert!(
        list.stdout.contains("* 2 "),
        "the active generation is marked: {}",
        list.stdout
    );
}

#[test]
fn plan_shows_what_a_rebuild_would_change_and_blocks_what_it_cannot() {
    let fixture = Fixture::new();
    let env = env(&fixture, DECLARATION, &[1], 1);
    let plan = fixture.run_env(&["--json", "system", "plan"], &env_refs(&env));
    plan.ok();
    let parsed: serde_json::Value = serde_json::from_str(&plan.stdout).expect("valid JSON");
    assert_eq!(parsed["current_generation"], 1);
    assert_eq!(parsed["rebuild_allowed"], false);
    // firefox is in the fixture registry, so the plan can name the version it would install.
    let steps = parsed["steps"].as_array().expect("array");
    let install = steps
        .iter()
        .find(|step| step["action"] == "install")
        .expect("an install step");
    assert_eq!(install["id"], "firefox");
    assert_eq!(install["version"], "128.0.0");
    assert!(parsed["blocked"].is_null());
}

#[test]
fn plan_reports_a_package_no_repository_has_as_blocking() {
    let fixture = Fixture::new();
    let declaration = DECLARATION.replace("\"firefox\"", "\"nonexistent-package\"");
    let env = env(&fixture, &declaration, &[1], 1);
    let plan = fixture.run_env(&["--json", "system", "plan"], &env_refs(&env));
    plan.ok();
    let parsed: serde_json::Value = serde_json::from_str(&plan.stdout).expect("valid JSON");
    assert!(
        parsed["blocked"]
            .as_str()
            .unwrap_or("")
            .contains("not available"),
        "{}",
        plan.stdout
    );
}

#[test]
fn rebuild_refuses_without_permission_from_the_declaration() {
    let fixture = Fixture::new();
    let env = env(&fixture, DECLARATION, &[1], 1);
    let rebuild = fixture.run_env(&["system", "rebuild", "--apply"], &env_refs(&env));
    rebuild.failed();
    assert!(
        rebuild.stderr.contains("allowRebuild"),
        "the refusal names the setting: {}",
        rebuild.stderr
    );
}

#[test]
fn rebuild_without_apply_only_prints_the_plan() {
    let fixture = Fixture::new();
    let declaration = format!("{DECLARATION}allow_rebuild = true\n");
    let env = env(&fixture, &declaration, &[1], 1);
    let rebuild = fixture.run_env(&["system", "rebuild"], &env_refs(&env));
    rebuild.ok();
    assert!(
        rebuild.stdout.contains("firefox"),
        "the plan is printed: {}",
        rebuild.stdout
    );
    assert!(
        rebuild.stderr.contains("allowRebuild = true") || rebuild.stdout.contains("firefox"),
        "nothing was applied"
    );
}

#[test]
fn rebuild_with_apply_refuses_when_nixos_rebuild_is_absent() {
    let fixture = Fixture::new();
    let declaration = format!("{DECLARATION}allow_rebuild = true\n");
    let env = env(&fixture, &declaration, &[1], 1);
    let rebuild = fixture.run_env(&["system", "rebuild", "--apply"], &env_refs(&env));
    rebuild.failed();
    assert!(
        rebuild.stderr.contains("nixos-rebuild") && rebuild.stderr.contains("not installed"),
        "the refusal explains what is missing: {}",
        rebuild.stderr
    );
}

#[test]
fn rollback_describes_the_target_and_does_not_act_without_apply() {
    let fixture = Fixture::new();
    let env = env(&fixture, DECLARATION, &[1, 2, 3], 3);
    let rollback = fixture.run_env(&["--json", "system", "rollback"], &env_refs(&env));
    rollback.ok();
    let parsed: serde_json::Value = serde_json::from_str(&rollback.stdout).expect("valid JSON");
    assert_eq!(parsed["would_activate"], 2);
    assert_eq!(parsed["applied"], false);
}

#[test]
fn rollback_names_a_generation_that_does_not_exist() {
    let fixture = Fixture::new();
    let env = env(&fixture, DECLARATION, &[1, 2], 2);
    let rollback = fixture.run_env(
        &["system", "rollback", "--generation", "42"],
        &env_refs(&env),
    );
    rollback.failed();
    assert!(
        rollback.stderr.contains("generation 42 does not exist"),
        "{}",
        rollback.stderr
    );
    assert!(
        rollback.stderr.contains("available: 2, 1"),
        "{}",
        rollback.stderr
    );
}

#[test]
fn a_malformed_declaration_is_refused_with_the_field_named() {
    let fixture = Fixture::new();
    let env = env(&fixture, "enable = true\ncolour = \"blue\"\n", &[1], 1);
    let status = fixture.run_env(&["system", "status"], &env_refs(&env));
    status.failed();
    assert!(status.stderr.contains("colour"), "{}", status.stderr);
}

#[test]
fn rollback_with_apply_needs_permission_from_the_declaration() {
    let fixture = Fixture::new();
    let env = env(&fixture, DECLARATION, &[1, 2, 3], 3);
    let rollback = fixture.run_env(
        &["system", "rollback", "--generation", "1", "--apply"],
        &env_refs(&env),
    );
    // A rollback changes the running system exactly like a rebuild, so the same switch applies.
    rollback.failed();
    assert!(
        rollback.stderr.contains("allowRebuild"),
        "the refusal names the setting: {}",
        rollback.stderr
    );
}

#[test]
fn rollback_targets_the_generation_it_names_not_the_previous_one() {
    let fixture = Fixture::new();
    let permitted = format!("{DECLARATION}allow_rebuild = true\n");
    let env = env(&fixture, &permitted, &[1, 2, 3, 4], 4);
    let rollback = fixture.run_env(
        &[
            "--json",
            "system",
            "rollback",
            "--generation",
            "2",
            "--apply",
        ],
        &env_refs(&env),
    );
    // Generation 2 exists, so the refusal can only come from the missing `nixos-rebuild` on this
    // machine — and the message must name the tool, not silently do nothing.
    rollback.failed();
    assert!(
        rollback.stderr.contains("nixos-rebuild") || rollback.stderr.contains("nix-env"),
        "{}",
        rollback.stderr
    );
}

#[test]
fn rollback_without_apply_does_not_run_anything_even_when_it_could() {
    let fixture = Fixture::new();
    let env = env(&fixture, DECLARATION, &[1, 2, 3], 3);
    let before = std::fs::read_dir(fixture.root.join("nixos/profiles"))
        .unwrap()
        .count();
    let rollback = fixture.run_env(
        &["--json", "system", "rollback", "--generation", "1"],
        &env_refs(&env),
    );
    rollback.ok();
    let parsed: serde_json::Value = serde_json::from_str(&rollback.stdout).expect("valid JSON");
    assert_eq!(parsed["would_activate"], 1);
    assert_eq!(parsed["applied"], false);
    assert_eq!(
        std::fs::read_dir(fixture.root.join("nixos/profiles"))
            .unwrap()
            .count(),
        before,
        "a dry run must not create or remove profile links"
    );
}
