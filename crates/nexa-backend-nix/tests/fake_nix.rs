//! Drives the adapter against a scripted stand-in for `nix`.
//!
//! This is a real test of the adapter: it spawns a process, builds the argument vector,
//! reads stdout and maps exit codes. Only the Nix implementation itself is simulated.
//!
//! A test that needs the real thing is gated on `NEXA_TEST_REAL_NIX=1`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use nexa_backend::PackageBackend;
use nexa_backend::model::{
    AttributeQuery, BuildRequest, DerivationSpec, InstallRequest, ProfileRef, ProgressEvent,
    ProgressSink, RemoveRequest, RollbackRequest, Scope, StorePath,
};
use nexa_backend_nix::{NixBackend, NixConfig};

const STORE_A: &str = "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-firefox-128.0.0";
const STORE_B: &str = "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-hello-2.12.1";

/// Serialises the tests in this binary.
///
/// Exec'ing a file fails with `ETXTBSY` if *any* process holds it open for writing, and a
/// `fork` in another thread inherits that descriptor across the fork/exec window. Writing the
/// fake script and spawning it are therefore done under one lock per test, so no test can fork
/// while another is writing its script.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Writes a `nix` script that answers each subcommand from canned output and logs argv.
struct FakeNix {
    dir: tempfile::TempDir,
    log: PathBuf,
    // Dropped when the test ends, releasing the lock.
    _serial: std::sync::MutexGuard<'static, ()>,
}

impl FakeNix {
    fn new() -> Self {
        let serial = SERIAL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("nix");
        let log = dir.path().join("argv.log");
        let body = r#"#!/bin/sh
echo "$@" >> "@LOG@"
# Consume global options; record whether the required experimental features were passed.
args=""
skip=0
seen_experimental=0
for a in "$@"; do
  if [ "$skip" = "1" ]; then
    case "$a" in *nix-command*) seen_experimental=1 ;; esac
    skip=0
    continue
  fi
  case "$a" in
    --extra-experimental-features|--store|--option) skip=1; continue ;;
    --version) echo "nix (Nix) 2.24.9"; exit 0 ;;
    --*) continue ;;
    *) args="$args|$a" ;;
  esac
done
if [ "$seen_experimental" = "0" ]; then
  echo "warning: experimental Nix features were not enabled explicitly" >&2
  exit 9
fi
first=$(echo "$args" | cut -d'|' -f2)
second=$(echo "$args" | cut -d'|' -f3)
case "$first" in
  eval)
    echo '{"name":"firefox","version":"128.0.0","description":"Mozilla Firefox web browser"}'
    ;;
  build)
    echo '[{"outputs":{"out":"@STORE_A@"}}]'
    ;;
  path-info)
    echo '[{"path":"@STORE_A@","nar_size":4096}]'
    ;;
  profile)
    case "$second" in
      list)
        echo '{"elements":{"firefox":{"active":true,"storePaths":["@STORE_A@"],"attrPath":"firefox"},"hello":{"active":true,"storePaths":["@STORE_B@"],"attrPath":"hello"}}}'
        ;;
      history)
        echo '[{"generation":1,"active":false},{"generation":2,"active":true}]'
        ;;
      add|remove|rollback)
        echo "{}"
        ;;
      *)
        echo "unknown profile subcommand $second" >&2
        exit 2
        ;;
    esac
    ;;
  store)
    case "$second" in
      ping) echo "pong" ;;
      verify)
        if [ -n "$FAKE_VERIFY_FAIL" ]; then
          echo "warning: @STORE_B@ is untrusted" >&2
          exit 1
        fi
        echo "all paths verified" ;;
      gc) echo "free 1048576 bytes" ;;
      info) echo '{"size":1048576}' ;;
      *) exit 2 ;;
    esac
    ;;
  flake)
    echo '{"locks":{"nixpkgs":{"locked":{"rev":"0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"}}}}'
    ;;
  *)
    echo "unsupported: $first" >&2
    exit 2
    ;;
esac
"#
        .replace("@LOG@", &log.display().to_string())
        .replace("@DIR@", &dir.path().display().to_string())
        .replace("@STORE_A@", STORE_A)
        .replace("@STORE_B@", STORE_B);
        // Safe against `ETXTBSY` because the whole test holds `SERIAL`: no other test thread
        // can `fork` (and inherit this file's write descriptor) between the write and the exec.
        std::fs::write(&script, body).expect("write fake nix");
        let mut perms = std::fs::metadata(&script).expect("stat").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).expect("chmod");
        Self {
            dir,
            log,
            _serial: serial,
        }
    }

    fn backend(&self) -> NixBackend {
        NixBackend::new(NixConfig {
            binary: self.dir.path().join("nix").display().to_string(),
            ..NixConfig::default()
        })
    }

    fn log(&self) -> BTreeMap<usize, String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .enumerate()
            .map(|(index, line)| (index, line.to_string()))
            .collect()
    }
}

fn profile() -> ProfileRef {
    ProfileRef::new("/nix/var/nix/profiles/per-user/test/profile", Scope::User)
}

#[tokio::test]
async fn identifies_the_backend() {
    let fake = FakeNix::new();
    let identity = fake.backend().identify().await.unwrap();
    assert_eq!(identity.name, "nix");
    assert_eq!(identity.version, "2.24.9");
    assert!(identity.reachable);
}

#[tokio::test]
async fn evaluates_package_metadata() {
    let fake = FakeNix::new();
    let info = fake
        .backend()
        .package_info(&AttributeQuery {
            flake: "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7".into(),
            attribute: "firefox".into(),
            system: "x86_64-linux".into(),
            timeout: std::time::Duration::from_secs(5),
        })
        .await
        .unwrap();
    assert_eq!(info.version.as_deref(), Some("128.0.0"));
    assert_eq!(
        info.description.as_deref(),
        Some("Mozilla Firefox web browser")
    );
}

#[tokio::test]
async fn builds_and_returns_store_paths() {
    let fake = FakeNix::new();
    let output = fake
        .backend()
        .build(
            &BuildRequest {
                spec: DerivationSpec {
                    flake: "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7".into(),
                    attribute: "firefox".into(),
                    locked_inputs: BTreeMap::new(),
                    drv_path: None,
                },
                allow_substitution: true,
                timeout: None,
            },
            &(),
        )
        .await
        .unwrap();
    assert_eq!(output.outputs.len(), 1);
    assert_eq!(output.outputs[0].as_str(), STORE_A);
    assert_eq!(output.primary().unwrap().name(), "firefox-128.0.0");
}

#[tokio::test]
async fn lists_installed_packages_and_generations() {
    let fake = FakeNix::new();
    let backend = fake.backend();
    let installed = backend.list_installed(&profile()).await.unwrap();
    assert_eq!(installed.len(), 2);
    assert_eq!(installed[0].name, "firefox");
    assert!(installed[0].store_path.is_some());

    let generations = backend.generations(&profile()).await.unwrap();
    assert_eq!(generations.len(), 2);
    assert_eq!(generations[0].number, 2);
    assert!(generations[0].current);
}

#[tokio::test]
async fn install_reports_the_new_generation() {
    let fake = FakeNix::new();
    let backend = fake.backend();
    let path = StorePath::parse(STORE_A).unwrap();
    let change = backend
        .install(
            &InstallRequest {
                profile: profile(),
                packages: vec![path],
                keep_generations: Some(10),
                atomic: true,
            },
            &(),
        )
        .await
        .unwrap();
    assert_eq!(change.generation, 2);
    let log = fake.log();
    let all: String = log.values().cloned().collect::<Vec<_>>().join("\n");
    assert!(all.contains("--keep-generations 10"), "{all}");
    assert!(all.contains("profile add"), "{all}");
}

#[tokio::test]
async fn remove_fails_when_the_package_is_not_installed() {
    let fake = FakeNix::new();
    let backend = fake.backend();
    let absent = StorePath::parse("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-absent").unwrap();
    let err = backend
        .remove(&RemoveRequest {
            profile: profile(),
            packages: vec![absent],
            keep_generations: None,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, nexa_backend::BackendError::NotFound { .. }));
}

#[tokio::test]
async fn rollback_targets_a_generation() {
    let fake = FakeNix::new();
    let backend = fake.backend();
    let generation = backend
        .rollback(&RollbackRequest {
            profile: profile(),
            to_generation: Some(1),
        })
        .await
        .unwrap();
    assert_eq!(generation, 2);
    let all: String = fake.log().values().cloned().collect::<Vec<_>>().join("\n");
    assert!(all.contains("profile rollback"), "{all}");
    assert!(all.contains("--to 1"), "{all}");
}

/// A real directory at a store path, removed on drop.
///
/// The test machine has no Nix store, so a store path is only "present" if the test makes it so.
struct PresentPath(std::path::PathBuf);

impl PresentPath {
    fn create(path: &str) -> Self {
        let path = std::path::PathBuf::from(path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for PresentPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn verifies_store_paths_and_detects_damage() {
    let fake = FakeNix::new();
    let backend = fake.backend();
    let good = StorePath::parse(STORE_A).unwrap();
    // `nix store verify` says nothing about paths that are absent from the store, so the
    // adapter asks the filesystem. The test therefore has to put the path where it looks.
    let _present = PresentPath::create(STORE_A);
    let healthy = backend.verify(std::slice::from_ref(&good)).await.unwrap();
    assert!(healthy.is_healthy());
    assert_eq!(healthy.ok.len(), 1);

    // The fixture marks STORE_B as untrusted; it does not exist on disk, so it is "missing".
    // The failure is requested through the environment the child inherits.
    let bad = StorePath::parse(STORE_B).unwrap();
    let damaged = backend
        .verify_with_env(&[bad], &[("FAKE_VERIFY_FAIL", "1")])
        .await
        .unwrap();
    assert!(!damaged.is_healthy());
    assert_eq!(damaged.missing.len(), 1);
    assert!(damaged.corrupt.is_empty());
}

#[tokio::test]
async fn rejects_system_scope_profiles_outside_managed_paths() {
    let fake = FakeNix::new();
    let backend = fake.backend();
    let rogue = ProfileRef::new("/home/user/system-profile", Scope::System);
    let err = backend
        .install(
            &InstallRequest {
                profile: rogue,
                packages: vec![StorePath::parse(STORE_A).unwrap()],
                keep_generations: None,
                atomic: true,
            },
            &(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, nexa_backend::BackendError::Inconsistent(_)));
}

#[tokio::test]
async fn reports_missing_binary_as_not_installed() {
    let backend = NixBackend::new(NixConfig {
        binary: "nexa-no-such-nix".into(),
        ..NixConfig::default()
    });
    assert!(matches!(
        backend.identify().await,
        Err(nexa_backend::BackendError::NotInstalled { .. })
    ));
}

#[tokio::test]
async fn progress_is_emitted_through_the_sink() {
    #[derive(Default)]
    struct Recorder(std::sync::Mutex<Vec<String>>);
    impl ProgressSink for Recorder {
        fn emit(&self, event: ProgressEvent) {
            let label = match event {
                ProgressEvent::Stage { key, .. } => format!("stage:{key}"),
                ProgressEvent::StageDone { key } => format!("done:{key}"),
                ProgressEvent::Progress { key, .. } => format!("progress:{key}"),
                ProgressEvent::Diagnostic(text) => format!("diag:{text}"),
            };
            self.0.lock().unwrap().push(label);
        }
    }

    let fake = FakeNix::new();
    let recorder = Recorder::default();
    fake.backend()
        .build(
            &BuildRequest {
                spec: DerivationSpec {
                    flake: "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7".into(),
                    attribute: "firefox".into(),
                    locked_inputs: BTreeMap::new(),
                    drv_path: None,
                },
                allow_substitution: true,
                timeout: None,
            },
            &recorder,
        )
        .await
        .unwrap();
    let events = recorder.0.lock().unwrap().clone();
    assert_eq!(events, vec!["stage:build", "done:build"]);
}

/// Exercises a real Nix installation when one is available.
#[tokio::test]
async fn real_nix_round_trip() {
    if std::env::var("NEXA_TEST_REAL_NIX").as_deref() != Ok("1") {
        return;
    }
    let backend = NixBackend::new(NixConfig::default());
    let identity = backend.identify().await.expect("nix must be installed");
    assert!(identity.reachable);
    assert!(!identity.version.is_empty());
    let _ = Path::new("/nix/store").exists();
}
