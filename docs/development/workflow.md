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

In practice, in `apps/nexa-cli`:

1. `src/cli.rs` - the clap variant, with a doc comment that becomes the help text.
2. `src/commands/<name>.rs` - one public `run` (or `list`/`show`) that takes `&Context`,
   returns `Result<()>`, prints through `crate::output`, and returns a `Serialize` struct for
   `--json`. Never print with `println!`/`eprintln!`: the crate denies those lints so that
   stdout/stderr discipline is checkable.
3. `src/lib.rs` - one arm in `dispatch`, mapping the parsed arguments to that call.
4. `apps/nexa-cli/tests/cli.rs` - an end-to-end test through `CARGO_BIN_EXE_nexa`, against the
   fixture registry and the scripted `nix` in `tests/support/mod.rs`.
5. `apps/nexa-cli/README.md` and `CHANGELOG.md` - a command that exists is documented.

A command that needs state written must record an operation through `nexa-state` (the engine
does this for installs; `verify` and `clean` do it themselves), so `nexa history` can always
answer "what happened to this machine?".

## Testing strategy

| Layer | How it is tested |
| --- | --- |
| Manifest, security, repository | Unit tests with fixtures; tampered inputs must fail. |
| Backend abstraction | `testing::NullBackend`, a real in-memory implementation of the trait. |
| Nix adapter | A scripted `nix` (`crates/nexa-backend-nix/tests/fake_nix.rs`) that logs argv and replays documented output. Tests are serialised because they exec a file. |
| Resolver | `FixtureRepo`, a repository generated on disk, one test per rule (cycle, conflict, requirement, reproducibility). |
| Transaction | `NullBackend` + in-memory state store; the failing-build test asserts the profile is untouched. |
| Profiles | `NullBackend` for status and drift, a temp dir for layout. |
| CLI | `apps/nexa-cli/tests/cli.rs`: the real binary, spawned, against a registry written to a temp dir and a stateful scripted `nix` that keeps a profile in a file. No root, no store, no network. |
| Signing, publishing, sync | Real chains and a real repository in a temp dir, read back through `file://`; tampered documents must be refused. |
| System | A directory laid out like `/nix/var/nix/profiles`, selected with `NEXA_SYSTEM_PROFILE_DIR`; the scripted `nixos-rebuild` is never executed. |

Tests never touch the real Nix store, never need root, and never reach the network.

## Commits and branches

- One logical change per commit, imperative subject, conventional prefix (`feat`, `fix`,
  `refactor`, `docs`, `test`, `chore`).
- Never push to another author's branch; never rewrite published history.
- A formatting-only commit from CI may land on a working branch (`style: cargo fmt [skip ci]`);
  rebase onto it rather than fighting it.

## Documentation map

| Change touches | Update |
| --- | --- |
| a user-visible command or behaviour | `CHANGELOG.md`, the crate `README.md`, `apps/nexa-cli/README.md` |
| a format or trust invariant | `DECISIONS.md` (a new `D-nnn`), the relevant RFC, `docs/security/` |
| a crate boundary | `docs/architecture/overview.md` |
| repository layout or publication flow | `docs/architecture/repository-architecture.md`, `docs/development/publishing.md` |
| system scope | `docs/architecture/nixos-integration.md`, RFC-010 |
| the phase plan | `ROADMAP.md`, `README.md` status table |

## Decisions and documentation

- A choice that affects users, format compatibility, or security goes in `DECISIONS.md` with
  its rationale and what was rejected.
- A design that spans several crates gets an RFC in `docs/rfcs/`.
- `CHANGELOG.md` records user-visible changes only.
