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

`nexa sync`, `nexa publish` and `nexa system` were added in Phases 7 and 8; the workspace
tooling (`nexa-build`-style `init`/`test`/`inspect` helpers) remains Phase 9 work.

## Phase 7 - Security hardening · done
TUF verification, `nexa-signing` (keys, chain assembly, rotation plans, atomic metadata writes),
`nexa-publish-core` (the publication pipeline and promotion), first-use trust with pinned
fingerprints, and the archive and policy checks. Remaining: a key rotation *ceremony* runbook for
operators, and delegated targets.

## Phase 8 - NixOS integration · done
`nix/modules/nexa.nix` with `services.nexa`, `nexa system status|plan|generations|rebuild|rollback`
reading real NixOS generations. The module writes one declaration file, never edits
`configuration.nix`, never touches the bootloader, and requires `allowRebuild` plus `--apply` for a
reconfiguration.

`systemPackages` reach `environment.systemPackages` through descriptors the publisher writes
(`packages/<id>/nexa-package.nix`, D-029), which is resolution at evaluation time, not configuration
generation — D-025 still holds. Checked in CI by 24 module-evaluation cases against nixpkgs 24.11
(three of them through a full `nixosSystem`) and by a VM test that boots a machine and inspects the
profile, the declaration file and the service list.

## Phase 9 - Public ecosystem · planned
`nexa-build` / `nexa-publish`, the official repository and channel contents, the community
repository policy, submission review tooling, and `infrastructure/{registry,binary-cache,
build-workers,signing}`.

## Phase 10 - Nexa Center · not started
Qt/QML GUI on top of the stable library API: browse, install, generations, doctor.

## Known gaps that block a 0.1 release

1. Release packaging: nothing is versioned or published yet, and there is no Nix derivation that
   builds the workspace. `services.nexa.package` therefore has no default and `diagnostics = true`
   without it is a `throw` (D-030).
2. Resolving across several repositories at once. `search`/`info`/`install` read one source and say
   so when more than one verified copy exists; there is no merge policy yet.
3. `nexa system rebuild --apply` and `rollback --apply` still need a real `nixos-rebuild` run: the
   VM test boots a machine and checks the declaration and profile, but does not perform a switch
   from inside the guest.
4. `nexa system rebuild` remains an operation against the user's own `configuration.nix`; what the
   module adds to `environment.systemPackages` is only what `configuration.nix` asks for.
5. Delegated targets (per-maintainer signing) are absent: one targets key signs every package.
