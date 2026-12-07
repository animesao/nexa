# Development workflow

## The quality gate

Every change must pass, locally and in CI:

```bash
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo test  --workspace --all-targets
cargo clippy --workspace --all-targets
```

CI runs these with `RUSTFLAGS=-D warnings`, so a warning is a failure. Never silence a lint to
get a green build: fix the code, or change the lint deliberately in `Cargo.toml` with a comment
saying why.

## Adding a crate

1. `crates/nexa-<name>/` with `Cargo.toml` (inheriting `version.workspace`, `edition.workspace`,
   `rust-version.workspace`, `license.workspace`, `repository.workspace`, `[lints] workspace = true`).
2. Add it to `members` in the root `Cargo.toml` and to `[workspace.dependencies]`.
3. `src/lib.rs` with `#![deny(missing_docs)]` and `#![forbid(unsafe_code)]` plus a doc example
   that compiles.
4. `README.md` stating: what the crate owns, what it deliberately does not, its public types,
   and its guarantees.
5. Tests for the behaviour, not for the shape: at least one success path and one failure path
   per public operation.

## Adding a manifest field

1. The type in `crates/nexa-manifest/src/manifest.rs`.
2. A validation rule in `validate.rs` with a `DiagnosticCode`.
3. The JSON Schema in `schemas/package.schema.json`.
4. The field table in `docs/package-format/manifest.md`.
5. The consistency test if the field is an enumeration or a limit.

`crates/nexa-manifest/tests/schema_consistency.rs` fails when these drift apart.

## Adding a CLI command

Only when the library support exists *and* is tested. A command that prints invented output is
a bug, not a stub. The order is always: library function with tests, then argument parsing,
then output formatting, then a test that exercises the argument parsing against the library.

## Testing strategy

| Layer | How it is tested |
| --- | --- |
| Manifest, security, repository | Unit tests with fixtures; tampered inputs must fail. |
| Backend abstraction | `testing::NullBackend`, a real in-memory implementation of the trait. |
| Nix adapter | A scripted `nix` (`crates/nexa-backend-nix/tests/fake_nix.rs`) that logs argv and replays documented output. Tests are serialised because they exec a file. |
| Resolver | `FixtureRepo`, a repository generated on disk, one test per rule (cycle, conflict, requirement, reproducibility). |
| Transaction | `NullBackend` + in-memory state store; the failing-build test asserts the profile is untouched. |
| Profiles | `NullBackend` for status and drift, a temp dir for layout. |

Tests never touch the real Nix store, never need root, and never reach the network.

## Commits and branches

- One logical change per commit, imperative subject, conventional prefix (`feat`, `fix`,
  `refactor`, `docs`, `test`, `chore`).
- Never push to another author's branch; never rewrite published history.
- A formatting-only commit from CI may land on a working branch (`style: cargo fmt [skip ci]`);
  rebase onto it rather than fighting it.

## Decisions and documentation

- A choice that affects users, format compatibility, or security goes in `DECISIONS.md` with
  its rationale and what was rejected.
- A design that spans several crates gets an RFC in `docs/rfcs/`.
- `CHANGELOG.md` records user-visible changes only.
