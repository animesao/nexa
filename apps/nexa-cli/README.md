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
| `doctor` | Backend, version, store, registry, state integrity, profile drift, policy. |
| `repo list/add/remove` | Register repositories. |
| `deps <package>` | Runtime dependency tree. |
| `profile list/show` | Profiles and their drift against the state store. |

Not implemented, and therefore absent rather than stubbed: `sync` (remote repositories are
fetched by `nexa-repository` but the index-to-registry bridge is not wired yet),
`system generations|rollback` (needs the NixOS module), `build`, `test`, `lint`, `publish`
(Phase 9).

## Conventions

- Results on stdout, progress and notes on stderr: `nexa list --json | jq` works.
- `--json` on every command that produces a list or a report.
- `--dry-run` wherever a plan exists; a dry run resolves, prints and records, and changes nothing.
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
