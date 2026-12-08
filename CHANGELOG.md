# Changelog

All notable changes to the Nexa Package System are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the
project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

Nothing has been released yet. This section records what exists in the tree, so it must only
list things that are implemented.

### Added

- Rust 2024 workspace with a pinned toolchain, workspace lints (`unsafe_code` forbidden) and a
  CI gate running `fmt`, `check`, `test` and `clippy` with `-D warnings`.
- `DECISIONS.md`, `ROADMAP.md` and architecture RFCs 001-006.
- `nexa-manifest`: the `package.toml` model, parser, validator with coded diagnostics, a
  curated SPDX list, and `schemas/package.schema.json` kept in step by a drift test.
- `nexa-security`: ed25519 signing, TUF roles (root, timestamp, snapshot, targets), canonical
  JSON, store-path-safe archive inspection, and a trust policy that refuses unfree and
  restricted licences by default.
- `nexa-network`: HTTP fetching with timeouts, retries, conditional requests and size limits.
- `nexa-repository`: repository and channel index formats with validation, the verified remote
  path, a metadata cache, and `LocalRegistry` for offline and test use.
- `nexa-backend`: the `PackageBackend` trait, backend-neutral model, validated `StorePath`,
  and a process runner with timeouts and process-group cleanup.
- `nexa-backend-nix`: the Nix adapter over documented CLIs, tested against a scripted `nix`.
- `nexa-state`: SQLite history with versioned migrations (including the item-outcome
  vocabulary added in migration 2).
- `nexa-resolver`: channel and version selection, dependency ordering, cycle and conflict
  detection, and reproducibility enforcement.
- `nexa-transaction`: build-then-apply engine with dry runs, upgrade replacement, staleness
  detection and history recording for both success and failure.
- `nexa-profiles`: profile layout, status, generation bookkeeping and drift reporting.
- `nexa-cli`: the `nexa` binary with `search`, `info`, `install`, `upgrade`, `remove`, `list`,
  `history`, `rollback`, `verify`, `clean`, `doctor`, `repo`, `deps` and `profile`, a
  `config.toml` with strict unknown-key rejection, stable exit codes, and `--json` on every
  command that reports something.
- Crash recovery: operations a killed process left open are marked `recovered` on the next
  run instead of looking like a permanent crash in `nexa doctor`.
- `nexa-signing`: key sets with one key per TUF role, owner-only key files, chain assembly
  (targets → snapshot → timestamp → root) with per-role expiry policy, rotation plans, and an
  atomic metadata writer. Every produced chain is verified with the client verifier before it is
  returned.
- `nexa-publish-core`: the publication pipeline — validation beyond the format (pinned 40-character
  flake revision, supported backend, channel match), manifest and index writes, `publication.json`,
  re-signing, and a read-back verification. Promotion copies tested bytes between channels without
  rebuilding; an existing version cannot be replaced with different content.
- `nexa-sync`: verified repository synchronisation. First-use trust by pinned root fingerprint (or
  explicit `--trust-on-first-use`), the root → timestamp → snapshot → targets walk, per-file digest
  checks against the signed targets, a staged copy swapped in with two renames, and `--offline`
  reporting of data age. A failed sync leaves the previous verified copy readable.
- `nexa-repository`: `trust` module (root fingerprints, first-use decisions), a caller-supplied
  fetch base, and verified metadata with the exact bytes that were checked.
- `nexa-state`: migration 3 adds repository trust state (accepted root, versions, fetch time,
  pinned fingerprints, first-use flag).
- `nexa-cli`: `nexa sync [--all|--refresh|--offline|--allow-expired]`, `repo add --root-key
  --trust-on-first-use`, `repo list` showing copy age and expiry, and `search`/`info`/`install`
  reading the verified local copy when no `paths.registry` is configured.
- `nexa-system` and `nix/modules/nexa.nix`: `services.nexa` with a declarative surface, and
  `nexa system status|plan|generations|rebuild|rollback` reading real NixOS generations. A rebuild
  requires `services.nexa.allowRebuild = true` plus `--apply`/`--switch`; nothing edits
  `configuration.nix` or the bootloader.
- `services.nexa.systemPackages` resolve to derivations through a per-package descriptor,
  `packages/<id>/nexa-package.nix` (D-029), and are added with `lib.mkAfter` so adding Nexa never
  removes a user package. A missing or invalid descriptor is a `throw` naming the package.
- `nexa publish package` writes the descriptor and binds the publication to a build record (D-027);
  one output per package, path-checked (D-028). `nexa system rollback --generation N --apply`
  targets a named generation through `nix-env --set` plus `nixos-rebuild switch` (D-031).
- Nix CI (`.github/workflows/nix.yml`): every Nix file is parsed, 24 module-evaluation cases run
  against nixpkgs 24.11 (three of them through a full `nixosSystem`), and a VM test boots a machine
  and checks the profile, the declaration file and the absence of a Nexa service.
- Tests: 16 signing-chain, 13 publication-lifecycle (10 end-to-end + 3 unit), 16 synchronisation
  (13 unit + 3 end-to-end), 22 system unit tests, 11 CLI `system` and 5 CLI `sync` end-to-end
  tests, alongside the existing 20 CLI end-to-end tests.
- End-to-end tests in `apps/nexa-cli/tests`: the real binary against a registry on disk and a
  stateful scripted `nix`, including a failed build that must leave the profile untouched.
- `nexa-repository`: `FixtureRepo::new_at`, so a test registry can outlive its constructor.
- Documentation: `README.md`, `docs/architecture/overview.md`,
  `docs/package-format/manifest.md`, `docs/package-format/repository.md`,
  `docs/security/threat-model.md`, `docs/development/workflow.md`.

### Not yet implemented

- `nexa-build`, and the builder tooling around it (`init`/`test`/`inspect`).
- A `pkgs.nexa` derivation: `services.nexa.package` has no default and `diagnostics = true`
  without it is a `throw` (D-030).
- Delegated TUF targets, an HTTPS publish transport, and a merge policy across several
  repositories.
- Repository signing and publishing tooling in `infrastructure/`.
- Nexa Center (Qt/QML).
