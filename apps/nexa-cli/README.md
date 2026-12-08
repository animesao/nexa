# nexa-cli

The `nexa` binary.

## What this crate owns

Argument parsing, configuration loading, wiring (`Context`), output formatting, and exit
codes. Nothing else: every decision a command makes lives in a library crate so the same code
can back a GUI, a daemon or a test.

## Commands

A command exists only when its library support exists and is tested.

| Command | What it does |
| --- | --- |
| `search <query>` | Search the configured package source, optionally per channel. |
| `info <package>` | Show a manifest: licence, systems, dependencies, pinned flake. |
| `install <package>` | Resolve, print the plan, build everything, switch the profile once. |
| `upgrade [package]` | The same, re-resolving installed packages. |
| `remove <package>...` | Remove packages; fails if one is not installed. |
| `list` | What the backend says is in the profile (never what the database says). |
| `history [--show ID]` | Recorded operations, with the exact plan each one ran. |
| `rollback [--generation N]` | Activate an earlier generation. |
| `verify` | Check installed store paths for damage. |
| `clean [--dry-run]` | Garbage-collect unreferenced store paths. |
| `platform [detect\|backends\|capabilities]` | What machine this is: distribution, arch, libc, init, privilege, managers. `--json` is a stable contract. |
| `backend list/info <name>/doctor [name]` | Every backend Nexa knows, what one can do here, and each usable backend's own health check. |
| `backend forget <id>` | Discard the record of an interrupted change, once `nexa verify` has established what happened. |
| `doctor` | Backend, version, store, registry, state integrity, profile drift, policy, interrupted changes. |
| `repo list/add/remove` | Register repositories; `add` pins a root fingerprint or takes `--trust-on-first-use`. |
| `sync [REPO...] [--all] [--refresh] [--offline] [--allow-expired]` | Fetch and verify repository metadata into a local copy. |
| `system status/plan/generations/rebuild/rollback` | Inspect NixOS generations and the declaration; reconfigure only with `--apply`/`--switch` and `allowRebuild = true`. |
| `deps <package>` | Runtime dependency tree. |
| `profile list/show` | Profiles and their drift against the state store. |

`nexa platform` and `nexa backend` are the cross-distribution surface: they report what this
machine is and what it can use, without assuming a distribution, an init system, a desktop, a
shell or root. `nexa backend info` never claims a capability the backend does not have, and the
`status` field it prints uses the same vocabulary as
`docs/cross-distribution/platform-support.md`.

Not implemented, and therefore absent rather than stubbed: `build`, `test`, `lint`, `publish`
(Phase 9; publication exists as the `nexa-publish-core` library, without a CLI front end).

## What happens to a failed operation

`install` and `upgrade` realise every derivation before touching the profile, so a build
failure means the active generation never changes. The attempt is still recorded, with the
reason, and shows up in `nexa history` as `failed`. An operation a process left `running`
(a crash, a `SIGKILL`, a closed terminal) is marked `recovered` at the start of the next
command, with a note to run `nexa verify`.

## Conventions

- Results on stdout, progress and notes on stderr: `nexa list --json | jq` works.
- `--json` on every command that produces a list or a report.
- `--dry-run` wherever a plan exists; a dry run resolves, prints and records, and changes nothing.
- History is written by the command that did the work, never by the formatting layer, so
  `--json` and text output can never disagree about what happened.
- Exit codes: `0` success, `1` user error (unknown package, conflict, failed build), `2` usage,
  `3` internal.
- No command edits configuration files or the NixOS configuration; where a setting is needed the
  command prints the exact key and file.

## Configuration

`$XDG_CONFIG_HOME/nexa/config.toml`, or `--config PATH`. Every key is optional:

```toml
channel = "stable"
profile = "default"
allow_channel_fallback = false
keep_generations = 10

[paths]
state_dir = "/home/you/.local/state/nexa"
cache_dir = "/home/you/.cache/nexa"
registry = "/srv/nexa-registry"

[backend]
name = "nix"
nix_binary = "nix"
command_timeout_secs = 3600

[policy]
allow_unfree = false
allow_community = false
allow_channels = ["testing"]
```
