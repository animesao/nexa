# Roadmap

Status legend: **done** (implemented and tested), **in progress**, **planned** (designed, not
built), **not started**.

The order is deliberate: each phase is usable on its own and the risky parts come early.
Nothing is advertised before it works - there are no stub commands.

## Phase 0 - Environment audit · done
Linux (Debian 12), Rust toolchain pinned to 1.91.0, Nix version support pinned to >= 2.19.0,
no root required for development or tests.

## Phase 1 - Decisions and RFCs · done
`DECISIONS.md`, `ROADMAP.md`, `docs/rfcs/`, `docs/architecture/overview.md`,
`docs/security/threat-model.md`.

## Phase 2 - Workspace and quality gate · done
Workspace with `edition = "2024"`, workspace lints (`unsafe_code = "forbid"`), CI running
`fmt` / `check` / `test` / `clippy` with `-D warnings`, per-crate READMEs.

## Phase 3 - Manifest engine · done
`package.toml` model, parser, validator with coded diagnostics, curated SPDX list,
`schemas/package.schema.json`, and a test that fails when the schema and the validator drift.

## Phase 4 - Repository engine · done
Repository and channel index formats with validation, TUF verification chain, `LocalRegistry`,
HTTPS fetching with a metadata cache, size and age limits.

## Phase 5 - Nix backend · done
`PackageBackend` trait, backend-neutral model, process runner (vectorised args, timeouts,
process-group kill, `ETXTBSY`-safe tests), and the Nix adapter: identify, evaluate, build,
realise, install, remove, list, generations, rollback, verify, garbage-collect.

## Phase 6 - Resolver, transactions, profiles, CLI · done
`nexa-resolver` (versions, dependency order, cycles, conflicts, reproducibility),
`nexa-transaction` (build-before-apply, dry runs, history, staleness), `nexa-profiles`
(status, drift), `nexa-state` (SQLite history with migrations).

`nexa-cli` (`apps/nexa-cli`) ships the commands that the libraries behind them support:
`search`, `info`, `install`, `upgrade [package]`, `remove`, `list`, `history`, `rollback`,
`verify`, `clean`, `doctor`, `repo list|add|remove`, `deps <package>` and
`profile list|show`. Every command honours `--json`, `--profile` and `--config`; exit codes
are stable (`0` success, `1` user error, `2` usage, `3` internal).

Crash recovery is in place: an operation a killed process left `running` is marked
`recovered` with an explanation on the next invocation, before anything new is recorded.

`apps/nexa-cli/tests/cli.rs` runs the real binary against a registry on disk and a stateful
scripted `nix`, covering install → list → verify → remove, a failed build that must leave the
profile untouched, history and rollback, doctor's failure modes, repository registration and
interrupted-operation recovery.

Deliberately **not** in this phase, and therefore not in the CLI: `nexa sync` (this release
reads a local registry or a cached remote index), `nexa system` (needs Phase 8),
`build`/`publish` (Phase 9).

## Phase 7 - Security hardening · done (ongoing)
Signing, TUF, archive inspection, trust policy with unfree refusal. Remaining: key rotation
ceremony documentation, and repository signing tooling in `infrastructure/signing`.

## Phase 8 - NixOS integration · planned
`nix/modules` module that creates the system profile and wires generations into the boot
loader, `nexa system generations` / `rollback`, and a NixOS VM test in `tests/nixos-vm`.
Never edits the user's `configuration.nix`.

## Phase 9 - Public ecosystem · planned
`nexa-build` / `nexa-publish`, the official repository and channel contents, the community
repository policy, submission review tooling, and `infrastructure/{registry,binary-cache,
build-workers,signing}`.

## Phase 10 - Nexa Center · not started
Qt/QML GUI on top of the stable library API: browse, install, generations, doctor.

## Known gaps that block a 0.1 release

1. Repository signing and publishing tooling, so a `stable` channel can exist at all. The
   verification side is implemented; the side that produces signed metadata is not.
2. Remote repository sync (`nexa sync`), so a user does not have to configure
   `paths.registry` by hand.
3. The NixOS module, without which system-scope commands are only testable in a VM.
4. A release: nothing is packaged, versioned or published yet.
