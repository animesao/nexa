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
- Documentation: `README.md`, `docs/architecture/overview.md`,
  `docs/package-format/manifest.md`, `docs/package-format/repository.md`,
  `docs/security/threat-model.md`, `docs/development/workflow.md`.

### Not yet implemented

- `nexa-cli` (the `nexa` binary), `nexa-build`, `nexa-publish`.
- The NixOS module in `nix/modules` and the VM tests.
- Repository signing and publishing tooling in `infrastructure/`.
- Nexa Center (Qt/QML).
