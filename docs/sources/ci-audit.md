# CI audit (0.3) — what the pipeline actually does

Written because the previous brief for this milestone assumed CI had no Rust toolchain. It did.
This document records the evidence, so the assumption is not repeated and does not drive work that
is not needed.

## The premise, checked

**Claim under test:** "CI had no Rust toolchain and so could not check the code."

**Finding: the claim is false, and appears to be a misreading of a different statement.** The
previous report said *the development sandbox* had no Rust toolchain ("`cargo` is absent; every
change is proven by CI"). CI is where the toolchain is.

Evidence, from the workflow files and a real run on `2714979`:

| Job | Toolchain step | Outcome |
|---|---|---|
| `rustfmt` | `dtolnay/rust-toolchain@stable` (+ rustfmt) | success |
| `check-test-clippy` | `dtolnay/rust-toolchain@stable` (+ clippy) | `cargo check`, `cargo test`, `cargo clippy` all success |
| `aarch64 (build and test)` | `dtolnay/rust-toolchain@stable` (+ clippy) | `uname` = aarch64, `cargo test`, `cargo clippy` all success |

Run `48157639126` (push, `2714979`): all three jobs completed successfully. Step-level conclusions
were read through the checks API. Job *log* bodies were not retrievable in this environment (the
log blob endpoint returned `EOF`), so the evidence is step conclusions plus the annotations the
failing runs produced below — not console output.

The important consequence: **red runs during the previous milestone were real compile failures.**
The sandbox genuinely has no `cargo` (`which cargo` is empty), and `static.rust-lang.org`,
`sh.rustup.rs`, `crates.io` and `index.crates.io` are all unreachable from it, so a local toolchain
cannot be installed even to cross-check. CI is the only compiler, and it was compiling.

## State as found

```text
rust-toolchain.toml   channel = "1.91.0", components rustfmt+clippy, profile minimal
Cargo.toml            rust-version = "1.85"        ← a different promise, untested before this change
.features             none: no crate in the workspace declares [features]
Cargo.lock            not committed (binary app, documented choice elsewhere)
```

## Gaps found and closed

| Gap | Why it mattered | Change |
|---|---|---|
| Doctests were never run | `cargo test --all-targets` skips them. A runnable example in `nexa-backend-nix`'s module docs had already rotted into a compile error — the first run of the new step failed on it | added `cargo test --workspace --doc` |
| No release build in CI | A debug build does not prove the release profile links | added `cargo build --workspace --release` |
| The declared MSRV was untested | `rust-toolchain.toml` pins 1.91.0 for development; `rust-version = "1.85"` is a promise to users. D-045's rationale explicitly rests on MSRV being 1.85 | added a `msrv (1.85)` job with `dtolnay/rust-toolchain@1.85.0` |

## Gaps found and deliberately not changed

| Observation | Why it is left alone |
|---|---|
| Actions are referenced by tag (`@v4`, `@v2`), not by commit SHA | Pinning by SHA is a hardening step the release workflow's brief asks for; changing every reference mid-milestone is a separate, reviewable change. Recorded as remaining work. |
| `rustfmt` job commits formatting to the branch | Pre-existing behaviour, and it is what produced the `style: cargo fmt [skip ci]` commits. Not altered. |
| No `--all-features` | The workspace has no `[features]` at all, so the flag is a no-op. Adding it would be theatre. |
| `Cargo.lock` is not committed | Pre-existing decision for a binary workspace; `release.yml` builds `--locked`, which is the guarantee that matters. |

## Commands this milestone actually ran

In CI (not locally — see above):

```text
cargo fmt --all -- --check          (rustfmt job)
cargo check --workspace --all-targets
cargo test  --workspace --all-targets
cargo clippy --workspace --all-targets
cargo test  --workspace --doc        ← new
cargo build --workspace --release    ← new
cargo check --workspace --all-targets   on 1.85.0  ← new
```

`--all-features` was considered and rejected for the reason above.
