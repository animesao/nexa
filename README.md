# Nexa Package System

Nexa is an independent package manager for Linux. Its first backend is Nix: Nexa reuses the
Nix store, NAR archives and binary caches instead of reinventing content-addressed storage,
and adds its own layer above them - a declarative `package.toml` manifest, signed repository
channels, a resolver, transactional profile changes, generations with rollback, and a CLI
that treats the user's profile as a first-class object.

It is *not* a wrapper around `nix-env`. Nexa has its own package format, its own repositories,
its own resolution rules and its own safety model. Nix is an implementation detail kept behind
one trait, so a second backend (or a future native builder) does not require rewriting Nexa.

```
package.toml  ──►  repository index  ──►  resolver  ──►  plan  ──►  transaction  ──►  profile
   (data)          (signed, HTTPS)      (versions,       (review-   (build first,      (generation,
                                          conflicts)       able)      apply once)        rollback)
```

## Status

Nexa is pre-1.0 and incomplete. This table is the honest state of the tree, not a wish list:

| Component | State |
| --- | --- |
| `nexa-manifest` - `package.toml` model, validation, JSON Schema | implemented, tested |
| `nexa-security` - ed25519 signatures, TUF metadata, archive safety | implemented, tested |
| `nexa-repository` - signed indexes, local registry, cached fetching | implemented, tested |
| `nexa-backend` - backend trait, process runner, store-path validation | implemented, tested |
| `nexa-backend-nix` - Nix adapter over documented CLIs | implemented, tested against a scripted `nix` |
| `nexa-state` - SQLite history, migrations | implemented, tested |
| `nexa-resolver` - versions, dependency order, conflicts, reproducibility | implemented, tested |
| `nexa-profiles` - profile layout, status, drift reporting | implemented, tested |
| `nexa-transaction` - build-then-apply engine, dry runs, history | implemented, tested |
| `nexa-cli` - the `nexa` command | **not implemented yet** |
| `nexa-build`, `nexa-publish` - developer tooling | **not implemented yet** |
| NixOS module (`nix/modules`) | **not implemented yet** |
| Nexa Center (Qt/QML GUI) | **not started**, by design (needs a stable API first) |

Nothing in this repository is published, and no command that is advertised in the roadmap
exists in a stub form: a command appears when it works. See `ROADMAP.md` for the phase plan
and `DECISIONS.md` for the choices already made.

## Design rules

1. **Layered, not monolithic.** Each crate has one responsibility and a README that states it.
   The backend is swappable; the CLI is a thin shell over library calls.
2. **No fictitious implementations.** No `TODO` where logic belongs, no command that prints
   fake output, no test claimed as passing without a recorded run.
3. **No `unsafe`, no `unwrap` outside tests, no warnings suppressed.** The workspace denies
   `unsafe_code`, and CI runs `fmt`, `check`, `test` and `clippy` with `-D warnings`.
4. **Subprocesses are structured.** Arguments are vectors, never shell strings; every child
   has a timeout and is killed with its process group.
5. **Nothing destructive happens implicitly.** No automatic `sudo`, no bootloader or partition
   changes, no editing of the user's NixOS configuration, no overwriting existing files.
6. **Security is explicit.** HTTPS is not authenticity: repository metadata is TUF-signed and
   artefacts are digest-pinned inside signed metadata. See `docs/security/threat-model.md`.
7. **Nix stays behind the adapter.** Only documented Nix CLI output is parsed, the supported
   version is pinned, and experimental interfaces are isolated in `nexa-backend-nix`.

## Building

Requires Rust 1.85 or newer (the pinned toolchain is 1.91.0 in `rust-toolchain.toml`).

```bash
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo test  --workspace --all-targets
cargo clippy --workspace --all-targets
```

These four commands are the quality gate; CI runs exactly them on every push.

## Documentation

- `docs/architecture/overview.md` - crate responsibilities and data flow
- `docs/package-format/manifest.md` - the `package.toml` format, field by field
- `docs/package-format/repository.md` - channels, index format, signing
- `docs/security/threat-model.md` - assets, adversaries, mitigations
- `docs/development/workflow.md` - how to add a crate, a field, or a command
- `docs/rfcs/` - the architecture decisions of record
- `ROADMAP.md`, `DECISIONS.md`, `CHANGELOG.md`

## Licence

Apache-2.0 OR MIT.
