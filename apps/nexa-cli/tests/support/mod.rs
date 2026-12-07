//! A stateful stand-in for `nix`, plus a throwaway environment for the CLI.
//!
//! The fake keeps a profile in a file and answers the documented subcommands from it, so an
//! `install` really changes what a later `list` reports. Everything runs in a temp directory:
//! no root, no store, no network.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    dead_code
)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::process::Command;

/// First store path the fake hands out (firefox 128).
pub const FIREFOX_128: &str = "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-firefox-128.0.0";
/// Second store path the fake hands out (firefox 129).
pub const FIREFOX_129: &str = "/nix/store/1b2c3d4f5g6h7j8k9l0m1n2p3q4r5s6v-firefox-129.0.0";
/// Store path for hello.
pub const HELLO: &str = "/nix/store/2c3d4f5g6h7j8k9l0m1n2p3q4r5s6v0x-hello-1.0.0";

const SCRIPT: &str = r#"#!/bin/sh
set -eu
state="@STATE@"
mkdir -p "$state"

# Strip Nexa's global options.
while [ $# -gt 0 ]; do
  case "$1" in
    --extra-experimental-features) shift 2; continue ;;
    --store) shift 2; continue ;;
    --option) shift 3; continue ;;
    --version) echo "nix (Nix) 2.24.9"; exit 0 ;;
    *) break ;;
  esac
done

cmd="$1"
shift

case "$cmd" in
  store)
    case "$1" in
      ping) echo "pong" ;;
      verify)
        # Nexa learns which paths are gone from this message, not from the filesystem.
        failed=0
        for p in "$@"; do
          case "$p" in
            /nix/store/*)
              if ! grep -qx "$p" "$state/store" 2>/dev/null; then
                echo "error: path '$p' does not exist" >&2
                failed=1
              fi
              ;;
          esac
        done
        [ "$failed" = 0 ] && echo "all paths verified"
        exit "$failed"
        ;;
      gc) echo "free 1048576 bytes" ;;
      *) exit 2 ;;
    esac
    ;;
  path-info)
    echo '[{"path":"@FIREFOX_128@","nar_size":4096}]'
    ;;
  build)
    if [ -f "$state/fail-build" ]; then
      echo "error: builder for '/nix/store/00000000000000000000000000000000-x.drv' failed with exit code 1" >&2
      exit 1
    fi
    installable=""
    for arg in "$@"; do installable="$arg"; done
    attr="${installable##*#}"
    case "$attr" in
      firefox) out="@FIREFOX_128@" ;;
      hello) out="@HELLO@" ;;
      *) echo "unknown attribute $attr" >&2; exit 1 ;;
    esac
    echo "[{\"drvPath\":\"/nix/store/00000000000000000000000000000000-x.drv\",\"outputs\":{\"out\":\"$out\"}}]"
    echo "$out" >> "$state/store"
    ;;
  profile)
    action="$1"
    shift
    profile=""
    to=""
    paths=""
    while [ $# -gt 0 ]; do
      case "$1" in
        --profile) profile="$2"; shift 2 ;;
        --to) to="$2"; shift 2 ;;
        --keep-generations) shift 2 ;;
        *) paths="$paths $1"; shift ;;
      esac
    done
    case "$action" in
      list)
        if [ ! -f "$state/profile" ]; then
          echo "error: profile \"$profile\" does not exist" >&2
          exit 1
        fi
        printf '{"elements":{'
        first=1
        while IFS= read -r line; do
          [ -n "$line" ] || continue
          [ "$first" = 1 ] || printf ','
          first=0
          name=$(basename "$line" | cut -c34-)
          printf '"%s":{"active":true,"storePaths":["%s"],"attrPath":"%s"}' "$name" "$line" "$name"
        done < "$state/profile"
        printf '}}\n'
        ;;
      history)
        if [ ! -f "$state/generations" ]; then
          echo "error: profile \"$profile\" does not exist" >&2
          exit 1
        fi
        count=$(wc -l < "$state/generations")
        n=1
        printf '['
        while [ "$n" -le "$count" ]; do
          [ "$n" -gt 1 ] && printf ','
          if [ "$n" = "$count" ]; then
            printf '{"generation":%s,"active":true}' "$n"
          else
            printf '{"generation":%s,"active":false}' "$n"
          fi
          n=$((n + 1))
        done
        printf ']\n'
        ;;
      add)
        # Real `nix profile add` creates the profile and its symlinked generation on first use.
        mkdir -p "$(dirname "$profile")"
        if [ ! -L "$profile" ]; then
          ln -s "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-profile" "$profile"
        fi
        touch "$state/profile"
        for p in $paths; do
          grep -qx "$p" "$state/profile" || echo "$p" >> "$state/profile"
        done
        echo g >> "$state/generations"
        ;;
      remove)
        touch "$state/generations"
        tmp="$state/profile.tmp"
        : > "$tmp"
        while IFS= read -r line; do
          [ -n "$line" ] || continue
          keep=1
          for p in $paths; do
            [ "$line" = "$p" ] && keep=0
          done
          [ "$keep" = 1 ] && echo "$line" >> "$tmp"
        done < "$state/profile"
        mv "$tmp" "$state/profile"
        echo g >> "$state/generations"
        ;;
      rollback)
        touch "$state/generations"
        # `--to N` moves the profile back to generation N: every generation after it is gone.
        if [ -n "$to" ]; then
          head -n "$to" "$state/generations" > "$state/generations.tmp"
          mv "$state/generations.tmp" "$state/generations"
        fi
        ;;
      *) exit 2 ;;
    esac
    ;;
  *) exit 2 ;;
esac
"#;

/// A ready-to-use CLI environment.
pub struct Fixture {
    dir: tempfile::TempDir,
    /// State directory handed to the CLI.
    pub state_dir: PathBuf,
    /// Cache directory handed to the CLI.
    pub cache_dir: PathBuf,
    /// The registry the CLI reads packages from.
    pub registry: PathBuf,
    /// The fake nix executable.
    pub nix: PathBuf,
    /// Where the fake keeps its profile state.
    pub nix_state: PathBuf,
    /// Configuration file.
    pub config: PathBuf,
}

impl Fixture {
    /// Build an environment with the standard fixture registry (firefox + hello).
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let registry = root.join("registry");
        // `new_at` does not own the directory, so dropping the handle leaves the tree on disk.
        drop(nexa_repository::testing::FixtureRepo::new_at(&registry));

        let nix_state = root.join("nix-state");
        std::fs::create_dir_all(&nix_state).expect("nix state dir");
        let nix = root.join("nix");
        let body = SCRIPT
            .replace("@STATE@", &nix_state.display().to_string())
            .replace("@FIREFOX_128@", FIREFOX_128)
            .replace("@HELLO@", HELLO);
        std::fs::write(&nix, body).expect("write fake nix");
        let mut perms = std::fs::metadata(&nix).expect("stat").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&nix, perms).expect("chmod");

        let state_dir = root.join("state");
        let cache_dir = root.join("cache");
        let config = root.join("config.toml");
        std::fs::write(
            &config,
            format!(
                r#"channel = "stable"
profile = "default"

[paths]
state_dir = "{}"
cache_dir = "{}"
registry = "{}"

[backend]
nix_binary = "{}"
command_timeout_secs = 60
"#,
                state_dir.display(),
                cache_dir.display(),
                registry.display(),
                nix.display()
            ),
        )
        .expect("write config");

        Self {
            dir,
            state_dir,
            cache_dir,
            registry,
            nix,
            nix_state,
            config,
        }
    }

    /// Run the real `nexa` binary against this fixture.
    pub fn run(&self, args: &[&str]) -> Output {
        let output = Command::new(env!("CARGO_BIN_EXE_nexa"))
            .arg("--config")
            .arg(&self.config)
            .args(args)
            .env("HOME", self.dir.path())
            .env("NEXA_STATE_DIR", &self.state_dir)
            .env("XDG_CACHE_HOME", &self.cache_dir)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("RUST_LOG")
            .output()
            .expect("run nexa");
        Output {
            status: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    /// The store paths the fake profile currently holds.
    pub fn profile_paths(&self) -> Vec<String> {
        std::fs::read_to_string(self.nix_state.join("profile"))
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.is_empty())
            .map(ToString::to_string)
            .collect()
    }

    /// Path of the database file.
    pub fn database(&self) -> PathBuf {
        self.state_dir.join("state.sqlite3")
    }

    /// Path inside the fixture root.
    pub fn path(&self, relative: &str) -> PathBuf {
        self.dir.path().join(relative)
    }
}

/// Captured command output.
pub struct Output {
    /// Exit code.
    pub status: i32,
    /// Standard output.
    pub stdout: String,
    /// Standard error.
    pub stderr: String,
}

impl Output {
    /// Assert success, printing both streams when it did not.
    #[track_caller]
    pub fn ok(&self) -> &Self {
        assert!(
            self.status == 0,
            "expected success, got {}\nstdout:\n{}\nstderr:\n{}",
            self.status,
            self.stdout,
            self.stderr
        );
        self
    }

    /// Assert a user error (exit code 1).
    #[track_caller]
    pub fn failed(&self) -> &Self {
        assert!(
            self.status == 1,
            "expected a user error (1), got {}\nstdout:\n{}\nstderr:\n{}",
            self.status,
            self.stdout,
            self.stderr
        );
        self
    }
}
