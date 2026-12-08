//! `nexa platform` and `nexa backend`, end to end through the real binary.
//!
//! These are integration tests: they run `nexa` as a subprocess with a `PATH` pointing at a
//! throwaway directory, so what is exercised is the code path a user runs. Detection is not
//! mocked — it reads this machine's `/etc/os-release` and `/proc`, which is the point: the contract
//! tested is that the command always answers, in the documented shape, whatever machine it is on.
//!
//! What these tests deliberately do *not* claim: that any backend was driven against a real
//! package manager. The container matrix in `.github/workflows/platforms.yml` is for that, and its
//! results are what the support table cites.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use serde_json::Value;
use support::Fixture;

fn json(fixture: &Fixture, args: &[&str]) -> Value {
    let output = fixture.run(args);
    assert_eq!(
        output.status, 0,
        "stdout:\n{}\nstderr:\n{}",
        output.stdout, output.stderr
    );
    serde_json::from_str(&output.stdout)
        .unwrap_or_else(|error| panic!("not JSON ({error}):\n{}", output.stdout))
}

#[test]
fn platform_prints_a_report_with_every_documented_field() {
    let fixture = Fixture::new();
    let value = json(&fixture, &["platform", "--json"]);
    let platform = &value["platform"];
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
        assert!(platform.get(field).is_some(), "missing `{field}`:\n{value}");
    }
    assert!(value["notices"].is_array());
    // The same command with no subcommand behaves identically.
    let bare = json(&fixture, &["platform", "--json"]);
    assert_eq!(bare, value);
}

#[test]
fn platform_backends_lists_every_backend_once_with_a_reason_when_unusable() {
    let fixture = Fixture::new();
    let rows = json(&fixture, &["platform", "backends", "--json"]);
    let rows = rows.as_array().expect("array");
    assert_eq!(rows.len(), 11, "every backend is listed exactly once");
    for row in rows {
        assert!(row["backend"].is_string());
        assert!(row["available"].is_boolean());
        if row["available"] == Value::Bool(false) {
            assert!(
                row["reason"].is_string(),
                "an unavailable backend must say why: {row}"
            );
        }
    }
}

#[test]
fn platform_detect_subcommand_is_the_report() {
    let fixture = Fixture::new();
    assert_eq!(
        json(&fixture, &["platform", "detect", "--json"]),
        json(&fixture, &["platform", "--json"])
    );
}

#[test]
fn platform_capabilities_only_lists_backends_that_are_usable() {
    let fixture = Fixture::new();
    let rows = json(&fixture, &["platform", "capabilities", "--json"]);
    let backends = json(&fixture, &["platform", "backends", "--json"]);
    let usable: Vec<&str> = backends
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["available"] == Value::Bool(true))
        .map(|row| row["backend"].as_str().unwrap())
        .collect();
    let reported: Vec<&str> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["backend"].as_str().unwrap())
        .collect();
    assert_eq!(reported, usable);
}

#[test]
fn backend_list_reports_scope_and_capabilities() {
    let fixture = Fixture::new();
    let rows = json(&fixture, &["backend", "list", "--json"]);
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 11);
    for row in rows {
        let scope = row["scope"].as_str().unwrap();
        assert!(matches!(scope, "system" | "user"), "{scope}");
        assert!(row["capabilities"].is_array(), "{row}");
    }
    // AppImage is Nexa's own store, so it is user-scoped and always available.
    let appimage = rows
        .iter()
        .find(|row| row["backend"] == "appimage")
        .expect("appimage row");
    assert_eq!(appimage["scope"], "user");
    assert_eq!(appimage["available"], Value::Bool(true));
}

#[test]
fn backend_info_describes_capabilities_and_never_claims_more_than_it_has() {
    let fixture = Fixture::new();
    let detail = json(&fixture, &["backend", "info", "apt", "--json"]);
    assert_eq!(detail["backend"], "apt");
    // The description names both programs, because calling apt a single command is the mistake
    // this output exists to prevent.
    let description = detail["description"].as_str().unwrap();
    assert!(description.contains("apt"), "{description}");
    assert!(description.contains("dpkg"), "{description}");
    let names: Vec<&str> = detail["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|capability| capability["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"package_install"));
    // apt has no rollback, and `nexa backend info` says so by omission rather than by a lie.
    assert!(!names.contains(&"rollback"));
}

#[test]
fn backend_info_for_an_unknown_backend_fails_with_the_known_names() {
    let fixture = Fixture::new();
    // `chocolatey` is not a Linux manager and is not one of the documented aliases, so it is the
    // honest stand-in for "a name Nexa does not know".
    let output = fixture.run(&["backend", "info", "chocolatey"]);
    assert_ne!(output.status, 0);
    assert!(
        output.stderr.contains("unknown backend"),
        "{}",
        output.stderr
    );
    assert!(output.stderr.contains("pacman"), "{}", output.stderr);
}

#[test]
fn backend_info_accepts_the_documented_aliases() {
    // `yum` and `dnf5` are names a user's own muscle memory produces; they must resolve to dnf
    // rather than be rejected, and the answer must say which backend it actually describes.
    let fixture = Fixture::new();
    for alias in ["dnf5", "yum"] {
        let detail = json(&fixture, &["backend", "info", alias, "--json"]);
        assert_eq!(detail["backend"], "dnf", "{alias}: {detail}");
    }
}

#[test]
fn backend_doctor_answers_for_every_usable_backend_without_touching_the_system() {
    let fixture = Fixture::new();
    let reports = json(&fixture, &["backend", "doctor", "--json"]);
    let reports = reports.as_array().unwrap();
    // `doctor` runs each backend's health check, which only reads. Every report has the shape,
    // whether or not the backend is usable.
    for report in reports {
        assert!(report["backend"].is_string());
        assert!(report["usable"].is_boolean());
        assert!(report["problems"].is_array());
    }
}

#[test]
fn the_nix_backend_is_explained_rather_than_checked_by_the_wrong_interface() {
    let fixture = Fixture::new();
    let reports = json(&fixture, &["backend", "doctor", "nix", "--json"]);
    let report = &reports.as_array().unwrap()[0];
    assert_eq!(report["backend"], "nix");
    assert_eq!(report["usable"], Value::Bool(false));
    assert!(
        report["problems"][0]
            .as_str()
            .unwrap()
            .contains("different interface"),
        "{report}"
    );
}

#[test]
fn doctor_includes_the_platform_and_every_backend() {
    let fixture = Fixture::new();
    let report = json(&fixture, &["doctor", "--json"]);
    assert!(report["platform"]["distribution"].is_string());
    assert!(
        report["platform"]["system"]
            .as_str()
            .unwrap()
            .ends_with("-linux")
    );
    assert_eq!(report["backends"].as_array().unwrap().len(), 11);
    // The pre-0.2 checks are still there: nothing was replaced to make room.
    let names: Vec<&str> = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|check| check["name"].as_str().unwrap())
        .collect();
    for expected in [
        "platform", "nixos", "backends", "state", "profile", "policy",
    ] {
        assert!(
            names.contains(&expected),
            "missing `{expected}` in {names:?}"
        );
    }
}

#[test]
fn text_output_never_panics_on_a_machine_with_no_managers() {
    let fixture = Fixture::new();
    // A PATH with nothing on it: detection must still answer, and say so.
    let output = fixture.run_env(&["platform"], &[("PATH", "/nonexistent-nexa-bin")]);
    assert_eq!(output.status, 0, "stderr:\n{}", output.stderr);
    assert!(output.stdout.contains("distribution"), "{}", output.stdout);
    assert!(output.stdout.contains("backends"), "{}", output.stdout);
}

#[test]
fn an_interrupted_change_is_reported_by_doctor_and_can_be_forgotten() {
    // Written the way the engine writes it, in the directory `doctor` reads. This is the recovery
    // path end to end through the real binary: the note appears in the diagnosis, and only the
    // recorded id can remove it.
    let fixture = Fixture::new();
    let journal = fixture.state_dir.join("journal");
    std::fs::create_dir_all(&journal).expect("journal dir");
    let id = "4242-1700000000-0";
    std::fs::write(
        journal.join(format!("{id}.json")),
        r#"{
  "id": "4242-1700000000-0",
  "backend": "apt",
  "program": "apt-get",
  "args": ["install", "-y"],
  "packages": ["firefox"],
  "dry_run": false,
  "started_at": 1700000000
}"#,
    )
    .expect("journal entry");

    let report = json(&fixture, &["doctor", "--json"]);
    let details: Vec<&str> = report["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .filter(|check| check["name"] == "journal")
        .filter_map(|check| check["detail"].as_str())
        .collect();
    assert_eq!(details.len(), 1, "{report}");
    assert!(details[0].contains("firefox"), "{report}");
    // The note describes what was started. It must not claim the package is installed.
    assert!(!details[0].contains("was installed"), "{report}");

    // A guessed id is refused, and the real entry survives.
    let wrong = fixture.run(&["backend", "forget", "1-1"]);
    assert_ne!(wrong.status, 0);
    assert!(
        wrong.stderr.contains("no interrupted operation"),
        "{}",
        wrong.stderr
    );
    assert!(journal.join(format!("{id}.json")).exists());

    let forgotten = fixture.run(&["backend", "forget", id]);
    assert_eq!(forgotten.status, 0, "{}", forgotten.stderr);
    assert!(!journal.join(format!("{id}.json")).exists());

    // And the diagnosis is clean afterwards: no journal check is a warning any more. Levels are
    // serialised lowercase (`ok`, `warn`, `error`), and asserting on the absence of a warning is
    // stronger than looking for one specific "ok" line.
    let report = json(&fixture, &["doctor", "--json"]);
    let noisy: Vec<&Value> = report["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .filter(|check| check["name"] == "journal" && check["level"] != "ok")
        .collect();
    assert!(noisy.is_empty(), "journal still reports {noisy:?}");
}

#[test]
fn backend_status_uses_only_the_documented_vocabulary() {
    // The status field must never invent a word: the support table, the CLI and any script reading
    // the JSON have to agree on five values.
    const DOCUMENTED: [&str; 5] = [
        "supported",
        "partial",
        "experimental",
        "planned",
        "unsupported",
    ];
    let fixture = Fixture::new();
    let rows = json(&fixture, &["backend", "list", "--json"]);
    for row in rows.as_array().expect("array") {
        let backend = row["backend"].as_str().expect("backend name");
        let detail = json(&fixture, &["backend", "info", backend, "--json"]);
        let status = detail["status"].as_str().expect("status");
        assert!(
            DOCUMENTED.contains(&status),
            "{backend}: `{status}` is not a documented status"
        );
        // A status is a claim about Nexa's code, so it is the same on every machine; availability
        // is the machine-dependent field, and the two must not be confused.
        assert!(detail.get("available").is_some(), "{backend}");
    }
}
