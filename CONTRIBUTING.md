# Contributing to Nexa

Thank you for helping. This file is deliberately short; the normative details live in
`docs/development/` and `docs/contributing/`.

## Ground rules

1. **No toy implementations.** A feature ships only with logic, error paths and tests.
2. **No `unwrap()` / `expect()` / `panic!` in non-test code.** The workspace lints deny them.
3. **No `unsafe`.** Forbidden at the workspace level.
4. **No new dependency without a note in `DECISIONS.md`** explaining maturity, licence and
   why the standard library is insufficient.
5. Public items are documented. Crate-level `README.md` stays accurate.

## Local workflow

```bash
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo test  --workspace --all-targets
cargo clippy --workspace --all-targets
```

All four must pass. CI runs the same commands.

## Package contributions

Packages are contributed as a `package.toml` manifest plus reproducible Nix inputs, then
validated with `nexa-build` and submitted with `nexa-publish` to the **testing** channel.
Nothing reaches `stable` without the review process described in
`docs/contributing/repository-policy.md`.

<!-- BEGIN CONTRIBUTORS -->
## Contributors

This list is generated automatically from git history by
`.github/workflows/contributors.yml`. Do not edit by hand.

| Contributor | Commits | GitHub |
|-------------|---------|--------|
<!-- END CONTRIBUTORS -->
