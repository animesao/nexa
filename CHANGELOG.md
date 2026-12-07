# Changelog

All notable changes to the Nexa Package System are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the
project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Rust 2024 workspace (`apps/`, `crates/`), pinned toolchain and dependency policy.
- Architecture RFCs RFC-001 … RFC-006, `ROADMAP.md`, `DECISIONS.md`.
- `nexa-manifest`: Nexa Package Manifest (`package.toml`) parser, validator and JSON Schema.
- `nexa-security`: ed25519 signing, TUF role metadata, archive-path safety checks.
- `nexa-repository`: signed repository index, local registry, caching fetch client.
- `nexa-backend` / `nexa-backend-nix`: backend trait and Nix adapter over documented Nix CLIs.
- `nexa-state`: SQLite state store with versioned migrations and operation history.
- `nexa-transaction`: plan → acquire → verify → apply engine with rollback safety.
- `nexa-profiles`: profile generations and reconciliation with the Nix backend.
- `nexa-cli`: the `nexa` command.
- `nexa-build`, `nexa-publish`: developer tooling for manifests and submissions.
