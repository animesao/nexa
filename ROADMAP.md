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

## Phase 2 - Workspace and quality gate · done (CLI pending)
Workspace with `edition = "2024"`, workspace lints (`unsafe_code = "forbid"`), CI running
`fmt` / `check` / `test` / `clippy` with `-D warnings`, per-crate READMEs.
The `nexa` binary lands with Phase 6, when there is something real to call.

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

## Phase 6 - Resolver, transactions, profiles, CLI · in progress
Done: `nexa-resolver` (versions, dependency order, cycles, conflicts, reproducibility),
`nexa-transaction` (build-before-apply, dry runs, history, staleness), `nexa-profiles`
(status, drift), `nexa-state` (SQLite history with migrations).

Remaining for this phase:
- `nexa-cli` (`apps/nexa-cli`) and the commands that become functional with it:
  `search info install remove list upgrade history rollback verify doctor clean repo` and
  `deps tree`.
- Crash recovery: close operations left `running` on the next start (the store already
  supports it; the CLI must call it).
- End-to-end test: local registry → plan → transaction → `NullBackend` → history, in `tests/integration`.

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

1. `nexa` binary and its commands.
2. An end-to-end integration test through a real (scripted) backend.
3. Repository signing tooling, so a `stable` channel can exist at all.
4. The NixOS module, without which system-scope commands are only testable in a VM.
