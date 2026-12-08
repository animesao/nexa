# Cross-distribution audit

Written before any change for the 0.2 cross-distribution milestone, against commit `b059a3e`.
It records what the tree actually does, every place where it assumes Nix, NixOS, systemd, a
particular filesystem layout, a particular CPU, a particular libc, root privileges or a
particular distributor's package manager — and what each assumption costs.

This is the *input* to the design, not a description of the result. `architecture.md` describes
what exists now.

## 1. What was there

| Area | State at `b059a3e` |
| --- | --- |
| Workspace | 15 crates + 1 CLI, 29 836 lines of Rust, edition 2024, `unsafe_code` forbidden |
| CLI | `search info install remove upgrade list history rollback verify clean doctor repo sync publish system deps profile` |
| Manifest | `package.toml` schema 1: `[package]`, `[compatibility]`, `[repository]`, `[dependencies]`, `[build]`, `[metadata]` |
| Resolver | channel/version selection, dependency ordering, cycle and conflict detection |
| Repository | signed TUF metadata, channels, local registry, verified remote copies |
| Signing | ed25519, root/targets/snapshot/timestamp, rotation plans |
| Backends | exactly one integration: `nexa-backend-nix` |
| State | SQLite, 4 migrations, operations/items/repositories/generations |
| Transactions | build-then-apply, dry run, generation math, recovery of interrupted operations |
| NixOS | `nix/modules/nexa.nix`, 24 evaluation cases, a VM test — all green in CI |

## 2. Every dependency on Nix and NixOS

### 2.1 The backend trait is a Nix trait wearing a neutral name

- **Where.** `crates/nexa-backend/src/behaviour.rs`, `model.rs`.
- **What.** `PackageBackend` requires `identify`, `package_info`, `find_attributes`, `build`,
  `realise`, `install`, `remove`, `list_installed`, `generations`, `rollback`, `verify`,
  `collect_garbage`. Every type is Nix-shaped: `StorePath` (32-character base32 hash),
  `DerivationSpec { flake, attribute }`, `AttributeCandidate`, `ProfileRef` (a `nix profile`
  symlink), `Generation`.
- **Why.** The only backend was Nix, so the "neutral" model was modelled on it.
- **Problem.** APT has no derivation, no flake and no store path; it has a package name, a
  version, a suite and a lock file. A backend that cannot express `build` cannot implement this
  trait without lying.
- **Proposed fix.** Keep `PackageBackend` untouched (it is the *artifact* backend contract that
  publishing and the NixOS module need) and add a second, capability-based contract for
  *system* package managers. Discovery, search, install, remove, upgrade, verify and refresh are
  separate capabilities; a backend declares what it has.
- **Risk.** Two contracts is real complexity. Mitigated by keeping them in one crate with one
  error type, and by documenting which layer uses which.

### 2.2 `Context` always constructs a Nix backend

- **Where.** `apps/nexa-cli/src/context.rs`, `Context::new`.
- **What.** `Box::new(NixBackend::new(...))` unconditionally; a missing `nix` fails later in every
  command.
- **Problem.** On a Debian machine with no Nix, `nexa list` cannot report anything at all, even
  though APT is right there.
- **Proposed fix.** `Context` gains a backend *set* chosen by platform detection plus
  configuration; `nexa list` reports every backend's installed packages, labelled by backend and
  by who installed them.
- **Risk.** Medium: `install`/`remove` currently assume a single backend. They will resolve
  through the selected system backend, and the Nix-backed user-profile path stays as it is.

### 2.3 `nexa doctor` hard-codes the Nix version floor

- **Where.** `apps/nexa-cli/src/commands/doctor.rs`, `use nexa_backend_nix::{MIN_NIX_VERSION,
  NixVersion}`.
- **Problem.** The CLI cannot even compile without the Nix crate, and its diagnostics assume
  `nix` is the thing that makes the machine able to install software.
- **Proposed fix.** `doctor` reports platform, permissions, every discovered backend and its
  capabilities. The Nix-specific version check moves into the Nix backend's `health_check`.

### 2.4 Store paths as the only identity of an installed package

- **Where.** `InstalledPackage.store_path: Option<StorePath>`, `nexa list`, `nexa verify`.
- **Problem.** dpkg knows `firefox 128.0-1`; it has no store path. A `None` store path works, but
  `verify` and `remove` take store paths, so neither operation can be expressed for APT.
- **Proposed fix.** Installed packages carry a backend-neutral reference (name, version,
  backend, optional store path). Verification for a system backend goes through that backend's
  own integrity check.

### 2.5 `[build]` is mandatory and must be Nix

- **Where.** `crates/nexa-manifest/src/manifest.rs` (`build: Build`, `backend` defaults to
  `"nix"`), `validate.rs` (`build.backend != "nix"` is an error).
- **Problem.** A package that is simply "the `firefox` that Debian ships" has nothing to build
  and no flake. Schema 1 cannot express it.
- **Proposed fix.** Schema 2 adds `[[variants]]` with `source =` one of `nexa`, `nix`, `native`,
  `flatpak`, `snap`, `appimage`, and makes `[build]` the *nexa* variant's build recipe rather
  than the only way to describe a package. Schema 1 documents keep parsing unchanged (§6).

### 2.6 Paths

- **Where.** `nexa-profiles/src/layout.rs:12` (`SYSTEM_PROFILE =
  /nix/var/nix/profiles/nexa/system`), `nexa-system/src/generations.rs:16`
  (`SYSTEM_PROFILE_DIR`), `apps/nexa-cli/src/commands/system.rs:390-394`
  (`/run/current-system/sw/bin/nixos-rebuild`, `.../nix-env`),
  `nexa-backend-nix/src/commands.rs:77` (system-scope guard on `/nix/var/nix/profiles/system`).
- **Problem.** These are NixOS layouts. On Debian they do not exist, and the code treats their
  absence as an error rather than as "this integration is not applicable".
- **Proposed fix.** The NixOS integration keeps them, behind an explicit "is this NixOS?"
  check; the portable core uses XDG directories only.
- **Risk.** Low: the paths are already concentrated in `nexa-system` and the Nix backend.

### 2.7 The system name is `std::env::consts::ARCH` + `-linux`

- **Where.** `apps/nexa-cli/src/context.rs:238`.
- **Problem.** This yields `x86_64-linux` for Nix, but on an Alpine machine the *userspace* is
  musl and a guest could be an aarch64 userspace on an x86_64 kernel. `std::env::consts`
  describes the build target of the binary, not the machine it is running on, and it knows
  nothing about libc.
- **Proposed fix.** `nexa-platform` detects `uname -m`, the ELF interpreter of `/proc/self/exe`
  or `/bin/sh` (which distinguishes glibc from musl), and reports both.

### 2.8 Nothing assumes systemd in Rust — but the CLI has no story for "no root, no daemon"

- **Where.** No `systemctl` call anywhere in Rust. Good.
- **Problem.** `nexa-system` assumes it can read `/nix/var/nix/profiles` and run
  `nixos-rebuild`; both need root on a real machine, and neither exists off NixOS.
- **Proposed fix.** Privilege detection in `nexa-platform`; `sudo`/`doas` described but never
  invoked implicitly; system changes remain explicit and gated.

### 2.9 The NixOS module is the only declarative surface

- **Where.** `nix/modules/nexa.nix`.
- **Problem.** None of it breaks portability, but it must not become a prerequisite. It stays a
  NixOS-only integration, evaluated only when the machine is NixOS.

### 2.10 The single Nix backend hides multi-user vs single-user installs

- **Where.** `NixConfig::default()` uses `binary: "nix"`; the store is assumed reachable.
- **Problem.** A single-user Nix install has no daemon and a store under `~/.nix`; a multi-user
  one has a daemon and `/nix/store`. Both must work, and the difference is observable
  (`nix store ping`, store directory, whether the current user can write it).
- **Proposed fix.** The Nix backend reports which installation it found and refuses system-scope
  operations it cannot perform.

## 3. Assumptions about CPU, libc, init and root

| Assumption | Where | Consequence if wrong |
| --- | --- | --- |
| Build-target arch equals machine arch | `context.rs:238` | Wrong `system`, so the resolver refuses every package |
| glibc | implicit in every binary built on the CI runner | The binary does not start on Alpine/musl |
| systemd present | none in Rust; the VM test boots a systemd NixOS | `nexa system` on a non-systemd system must say so, not fail obscurely |
| root available | `nexa system rebuild/rollback` | On a non-root user these must refuse with a clear reason |
| A distributor package manager exists | not assumed yet | A container with no manager must still let Nexa work |

## 4. What this milestone changes, and in what order

1. `nexa-platform`: detection with no assumptions, tests for every documented field.
2. `nexa-backend` grows a capability-based *system* contract next to the existing artifact
   contract. Nothing existing is removed.
3. `nexa-backend-native`: one shared adapter frame (structured argv, no shell, timeouts,
   lock-file awareness, dry run) plus per-manager command descriptions for apt, dnf, pacman,
   zypper, apk, xbps and portage.
4. Nix backend: keep it, add distribution-independence (it already only needs `nix`).
5. Manifest schema 2: variants and native references, schema 1 still parsed.
6. CLI: `nexa platform …`, `nexa backend …`, extended `nexa doctor`, backend-aware
   `list`/`install`.
7. Docs, CI matrix, and an honest platform-support table.

## 5. What is *not* attempted

- No fake backends. A backend that cannot run its commands is reported as unavailable, and a
  capability it does not have is reported as missing, in text and in JSON.
- No AUR, no COPR, no third-party repository enablement.
- No automatic Nix installation, no implicit `sudo`, no shell interpolation.
- No claim that a platform is *Supported* unless an integration test actually ran on it.
