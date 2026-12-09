# Phase 0 — audit for the multi-source milestone

Written against `b381f38` (branch `arena/dbef1378-nexa`). This is the input to the work, not a
description of it; the report (`REPORT-SOURCES.md`) says what the tree looks like afterwards and
where this document turned out to be wrong.

## 1. Stack

Rust 2024, MSRV **1.85** (workspace `rust-version`), 19 library crates plus `apps/nexa-cli`.
`tokio` async, `reqwest` with rustls, `rusqlite` (bundled SQLite) for state, `clap` for the CLI,
`serde`/`toml`/`serde_json` for data, `sha2`/`ed25519-dalek` for digests and signatures.
Lints are strict: `clippy::pedantic` + `nursery` warn, and **`unwrap_used`, `expect_used`,
`panic`, `indexing_slicing`, `todo`, `unimplemented`, `print_stdout` are denied** workspace-wide.
`unsafe_code = "forbid"`. Every crate `#![deny(missing_docs)]`.

Consequences for new code: no `unwrap()` outside `#[cfg(test)]`, no indexing outside tests, every
public item documented, and **no `todo!()` as a placeholder** — an unimplemented capability must be
an explicit `unsupported` result, not a panic.

## 2. Module map, as it actually is

| Crate | What it owns | State |
| --- | --- | --- |
| `nexa-platform` | `/etc/os-release`, arch via ELF interpreter, libc, init, root/sudo/doas, manager discovery + version probes | **complete, tested**, 8 real distributions in CI |
| `nexa-backend` | `PackageBackend` (artifact contract), `SystemBackend` (distribution managers), `Capability` (12 values), errors, `select.rs` | **complete** |
| `nexa-backend-native` | apt, dnf, pacman, zypper, apk, xbps, portage: one spec table + one adapter frame, argv-only, locks, journal | **complete**; five managers have a live install/remove/upgrade cycle in CI |
| `nexa-backend-nix` | Nix: store, profiles, generations, fake-Nix tests | **complete** |
| `nexa-backend-apps` | Flatpak, Snap, **AppImage** (store, digest, desktop entry) | complete; AppImage is the only *artifact-owning* backend |
| `nexa-manifest` | `package.toml`, schema 1 and 2, `[[variants]]`, validation, diagnostics, licences | **complete**; schema 2 has `native`/`nix`/`flatpak`/`snap`/`appimage` variants |
| `nexa-resolver` | dependency resolution for the Nix path | complete |
| `nexa-router` | variant selection → `Route` (backend, identifier, capabilities, privileges, rejections) | **complete, tested** |
| `nexa-exec` | `Plan`, `execute` with before/after confirmation, ledger recording | **complete** |
| `nexa-state` | SQLite, 7 migrations, operations/items, ownership classification, repositories | **complete** |
| `nexa-repository` | `repository.json`, `<channel>/index.json`, `PackageEntry`, `LocalRegistry`, TUF trust, cache | **complete for the Nix artefact path** |
| `nexa-sync` | sync pipeline, verified copies, atomic commit, conditional requests | **complete** |
| `nexa-signing`, `nexa-security` | TUF roles, ed25519 keys, signing/verification, expiry | **complete** |
| `nexa-publish-core` | validate → write → index → re-sign chain | **complete** |
| `nexa-network` | `HttpFetcher` + `FetchPolicy`: body limit, timeout, retries with backoff, redirect policy, conditional requests | **complete** |
| `nexa-system` | `nexa system` (NixOS declarations) | complete |
| `apps/nexa-cli` | ~45 subcommands, `--json` per command, config, contexts | **complete** |

## 3. What this milestone needs and does not exist

Nothing in the tree represents an **external source that is not a package manager**:

1. **No unified package identity across sources.** `nexa_manifest::PackageId` identifies a Nexa
   package; a manager's name is a bare `String` inside `SystemPackage`; a Flatpak id is a string in
   a variant. There is no `pacman:firefox` vs `nixpkgs:firefox` vs `aur:yay` distinction anywhere.
2. **No source adapter contract.** `SystemBackend` is a *manager* contract (install/remove/upgrade
   named packages) and `PackageBackend` is an *artifact* contract. Neither can express "search a
   remote catalogue and return candidates with trust and compatibility", which is what GitHub
   Releases and AUR need.
3. **No AUR, no GitHub, no Nixpkgs-as-a-source.** Nix is reachable only as an install target chosen
   by the router; there is no `nix search` path and no way to ask "what does nixpkgs have".
4. **No index generator for a package catalogue.** `nexa-publish-core` writes an index of *artefacts
   it published*; nothing turns a directory of manifests into a searchable index deterministically.
5. **No artifact installation for archives.** AppImage is stored whole; there is no safe
   `tar`/`zip` extraction, no portable-binary strategy, no per-application directory layout.
6. **No update checking for installed non-Nix packages** beyond `nexa verify`.
7. **No community repository semantics.** `nexa repo add` exists and requires a TUF root; there is no
   notion of an unsigned community catalogue, and no per-repository trust level that *changes
   behaviour*.

## 4. Architectural conflicts, and the decisions they force

| Conflict | Resolution |
| --- | --- |
| `Capability` enum is closed and distribution-flavoured (12 values, all manager-shaped) | **Do not extend it.** A new `nexa-source` crate gets its own `SourceCapability` vocabulary; `SystemBackend` keeps its 12 values and its tests. Two vocabularies, two contracts, no widening of an interface other crates depend on. |
| `nexa-manifest` schema 2 variants describe *how to install*, not *where an artifact comes from or how to verify it* | Extend **additively**: a new optional `[[artifacts]]` section in schema 3, with schema 1 and 2 still parsing byte-for-byte as they do. A schema bump that breaks older manifests is forbidden by the brief and by D-030's spirit. |
| `nexa-router` already decides backend/identifier from a manifest | The source adapters **feed** the resolver; they do not replace the router. A `github:` install produces a `Route` with backend `appimage`/`portable`, and the existing execution path performs it. |
| `nexa-network` has one fetcher with a fixed policy | GitHub needs its own headers, token, rate-limit handling and 403/404/429 semantics. It gets a typed client on top of `HttpFetcher`, not a fork of it. |
| The CLI already has `nexa update` = metadata refresh (D-044) | The brief asks for `nexa refresh` / `nexa check-updates`. `nexa update` keeps its meaning; `nexa refresh` becomes an alias for it, and `check-updates` is a **new** command. No existing command changes meaning. |

## 5. What is reused, not rebuilt

- **Network**: `nexa_network::{HttpFetcher, FetchPolicy}` — body limits, retries, redirect policy
  already written and tested. GitHub and AUR clients are built on it.
- **Trust/signing**: `nexa_security::tuf`, `nexa_signing`. Community repositories reuse the TUF
  machinery; a new trust *level* type sits above it.
- **State**: `nexa_state` gains tables; migration 8 onwards. No second database.
- **Index format**: `RepositoryIndex`/`ChannelIndex` are extended with optional fields rather than
  replaced; an existing repository keeps parsing.
- **The execution path**: `nexa_exec::execute` with before/after confirmation performs whatever the
  route names. A GitHub artifact install becomes a backend operation, not a second executor.
- **Archives**: `tar` is already a workspace dependency (used by `nexa-publish-core`). Safe
  extraction is new code over it.

## 6. Plan of record

The brief's 14 phases, in dependency order, with what is honestly achievable in one pass marked:

| Phase | Work | Reachable now |
| --- | --- | --- |
| 1 | `nexa-source`: identifiers, capabilities, models, `SourceAdapter`, `SourceRegistry` | **yes** |
| 2 | Nixpkgs source adapter over the existing Nix backend | **yes** |
| 3 | Pacman source adapter wrapping the finished backend | **yes** |
| 4 | AUR: RPC, PKGBUILD fetch, diff, unprivileged makepkg build | **yes** (build path untestable in CI without an Arch container — stated, not hidden) |
| 5 | Manifest schema 3: artifacts, upstream, install strategy | **yes** |
| 6 | Index generator + community repositories + git/https/local transports | **yes** |
| 7 | GitHub Releases adapter + `install github:owner/repo` | **yes** |
| 8 | Update proposals from upstream releases | partially |
| 9 | Trust levels wired into install decisions | **yes** (TUF machinery exists) |
| 10 | Unified `search`/`info` across sources | **yes** |
| 11 | Unified install dispatch | for the paths above |
| 12–14 | Developer docs, catalog template, report | **yes** |

Anything not reached is reported as `NOT IMPLEMENTED` with the reason, and no capability is
advertised for it.
