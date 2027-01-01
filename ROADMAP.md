# Roadmap

## Unified install transaction (RFC-012, proposed)

**Stage A is implemented; stages B–J are not.** The candidate model, compatibility evaluation,
validation and the deterministic resolver exist in `nexa-source`, and `nexa resolve` ranks candidates
from several sources and explains every refusal. No install, remove, upgrade or transaction exists:
the staged plan is in §19 of `docs/rfcs/012-unified-install-transaction.md`, and nothing in it may be
reported as working before its exit criteria have a passing test.

Design and the open questions behind it: `docs/architecture/unified-package-candidate.md`.

Bounded by decisions already in force:

* one backend per transaction (`Plan::single_backend`), so a single command still cannot span two
  managers;
* `Rollback` stays a Nix-only claim (D-043) — native managers get compensating actions, not rollback;
* consent is bound to a plan digest, and `--yes` does not cover privilege or an untrusted source;
* portable install beyond AppImage is blocked on extraction hardening (RFC-012 §10.4).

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

`nexa sync`, `nexa publish` and `nexa system` were added in Phases 7 and 8. `nexa-build`
(`init`/`validate`/`build`/`inspect`/`test`) is a second binary in `apps/nexa-cli`, and
`nix/packages/nexa.nix` is the `pkgs.nexa` derivation.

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

## Phase 11 - Cross-distribution Linux support · done (0.2)

Nexa is no longer a NixOS-only manager. The core is distribution-independent and each backend is an
adapter:

- **Detection** (`nexa-platform`): `/etc/os-release` read as a declaration, arch and libc from the
  ELF interpreter, nine init systems plus none, root/`sudo`/`doas`, and every manager discovered by
  probing its programs. An unknown distribution is a value, not an error; observed facts beat
  `ID_LIKE`.
- **A second contract** (`SystemBackend`): search, install, remove, upgrade, verify, and an honest
  capability list. `PackageBackend` is unchanged.
- **Seven native backends** (`nexa-backend-native`): apt+dpkg, dnf (and dnf5 by alias), pacman,
  zypper, apk, xbps, portage — one adapter frame and one spec table, argv-only, lock files reported
  and never removed, privilege checked before spawning, dry run only where a real flag exists, and a
  recovery journal so an interrupted change is discoverable.
- **Optional integrations** (`nexa-backend-apps`): Flatpak (from remotes you configured, never
  `remote-add`), Snap (when snapd runs), AppImage (Nexa's own store, digest-verified).
- **Manifest schema 2**: `[[variants]]` for nexa/nix/native/flatpak/snap/appimage sources with
  constraints, plus a selector whose result explains every rejection. Schema 1 still reads.
- **CLI**: `nexa platform [detect|backends|capabilities]`, `nexa backend list|info|doctor|forget`,
  a richer `nexa doctor`, all with stable JSON.
- **Evidence**: a container matrix that runs the real binary inside Debian 12, Ubuntu 24.04, Fedora
  40, Arch, openSUSE Tumbleweed, Alpine 3.20, Void and Gentoo stage3, plus an apt job that parses
  real `apt-cache`/`dpkg-query` output. Green in CI.

Only apt is **Supported**; the other native backends are **Partial** because the matrix never
installs a package. `docs/cross-distribution/platform-support.md` says what would upgrade each row,
and `REPORT.md` records the gaps without softening them.

### Package execution and backend routing (0.3, in progress)

- **`nexa-router`**: the 9-rule selector behind a `Router` that returns a `Route` carrying the
  backend, the identifier, the required capabilities, the privilege requirement, every rejected
  variant with its reason, and warnings.
- **`nexa-exec`**: `plan_for` (a printable, serialisable `Plan`), `execute` (ask the backend before
  and after, conclude only from a transition), `record_outcome` / `record_failure`. Only a
  confirmed change is a success (D-041).
- **`nexa-state`**: `operation_items` carries `backend` and `source` (migration 5) and both
  vocabularies admit `ambiguous` (migration 6); `Ownership::classify` answers who installed a
  package from the ledger (D-042).
- **`nexa-cli`**: `nexa install|upgrade|remove` route a managed package to its manager, print the
  plan first, refuse without privilege rather than escalating, and record what the backend
  confirmed; `--backend`, `--variant`, `--take-over`; `history --show` reports backend and source.
  A package with only a `[build]` recipe keeps going to the transaction engine.
- **`nexa-repository`**: `manifest_v2`, sharing the verified-bytes reader with `manifest`.

Evidence: 19 execution tests against scripted backends, a ledger round-trip for `ambiguous`, and 9
end-to-end CLI tests against a fake `flatpak` that keeps its own installed list. No live apt, dnf,
pacman, Flatpak or snapd install is exercised yet.

## Phase 9 - Public ecosystem · in progress
Done: `nexa-build` (`init`/`validate`/`build`/`inspect`/`test`), `nexa publish`, and the
`pkgs.nexa` derivation (`nix/packages/nexa.nix`, built from the workspace with `Cargo.lock`).
Remaining: the official repository and channel contents, the community repository policy,
submission review tooling, and `infrastructure/{registry,binary-cache,build-workers,signing}`.

## Phase 10 - Nexa Center · not started
Qt/QML GUI on top of the stable library API: browse, install, generations, doctor.

## Known gaps that block a 0.2 release

1. `pkgs.nexa` is not in nixpkgs: the derivation lives at `nix/packages/nexa.nix` and CI only
   parses it, so `services.nexa.package` still has no default and `diagnostics = true` without it
   is a `throw` (D-030). A real `nix-build` of the derivation is not in CI yet.
2. Resolving across several repositories at once. `search`/`info`/`install` read one source and say
   so when more than one verified copy exists; there is no merge policy yet.
3. `nexa system rebuild --apply` and `rollback --apply` still need a real `nixos-rebuild` run: the
   VM test boots a machine and checks the declaration and profile, but does not perform a switch
   from inside the guest.
4. `nexa system rebuild` remains an operation against the user's own `configuration.nix`; what the
   module adds to `environment.systemPackages` is only what `configuration.nix` asks for.
5. Delegated targets (per-maintainer signing) are absent: one targets key signs every package.
6. **One package per command on the native path.** `nexa install --backend apt firefox` works, but a
   plan spanning several backends is refused by design (`Plan::single_backend`), and `nexa remove`
   takes one native package at a time; removing several in one command still goes through the
   profile engine.
7. **Two native backends never install in CI.** The `live` matrix installs, verifies, refreshes,
   upgrades and removes a real package with apt, dnf, pacman, zypper and apk; xbps and portage run
   only the read-only `detect` matrix, which is why exactly those two are `partial`.
8. **Flatpak, Snap and AppImage are tested against fakes**, not against a live Flatpak, snapd or a
   real publisher's AppImage.
9. **aarch64 is executed** in `Platforms` (`ubuntu-24.04-arm`, native build plus the workspace test
   suite, and the ARM binary run inside `ubuntu:24.04` and `debian:12`), but no `live` entry installs
   a package on ARM yet: the lifecycle is proven on `x86_64` only.
