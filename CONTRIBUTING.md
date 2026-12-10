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

### Step-by-step: contribute your package

1. **Run the master setup** — `nexa setup` configures your machine, connects to the official
   Nexa repository, and optionally sets up your own repository for publishing. See
   `docs/development/master-setup.md` for the full walkthrough.

2. **Write `package.toml`** — see `docs/package-format/manifest.md` for the full field reference.
   Example: `example-packages/my-app/package.toml`.

3. **Write a Nix flake** that builds your package — see `example-packages/my-app/flake.nix`.
   The flake must pin a full 40-character commit revision; `path:/` and branches are refused.

4. **Validate the manifest**:
   ```bash
   nexa build lint package.toml
   # or
   cargo run -p nexa-cli -- build lint package.toml
   ```

5. **Build locally**:
   ```bash
   nix build .#<your-attribute>
   ```

6. **Publish to your repository** — via `nexa-publish-core` Rust API (the `nexa publish` CLI
   is Phase 9 work and not yet implemented). Publish to the `testing` channel first.

7. **Promote to `stable`** — so all users can install with `nexa install <your-package>`.

8. **Users install**:
   ```bash
   nexa repo add your-repo https://your-repo/ --root-key <fingerprint>
   nexa sync your-repo
   nexa install <your-package>
   ```

### Multi-backend packages (schema 2)

To support `apt`, `pacman` and your own Nexa in one package, use `[[variants]]` in
`package.toml` (schema 2). See `docs/development/adding-packages.md` → "Мультибэкенд".

Note: on version 0.1.3 the variant selector is not yet called by `nexa install`. Publish
with a single backend (recommended: Nix) until the selector is connected.

### Where to get help

- `QUICK_START_PACKAGE.md` — how to add your package to Nexa in 10 minutes (start here)
- `docs/development/master-setup.md` — master setup: connect repositories and publish your packages
- `docs/development/adding-packages.md` — complete publishing tutorial
- `docs/organization/package-database.md` — common package database via GitHub
- `docs/organization/central-repository.md` — nexa-linux organization as central package hub
- `docs/organization/package-submission.md` — how to submit packages to nexa-linux
- `docs/package-format/manifest.md` — `package.toml` format reference
- `docs/package-format/repository.md` — repository structure
- `docs/development/publishing.md` — `nexa-publish-core` pipeline
- `docs/security/key-management.md` — TUF key management

<!-- BEGIN CONTRIBUTORS -->

| Contributor | Commits | GitHub |
|-------------|---------|--------|
| arena | 233 |  |
| animesao | 219 | [animesao](https://github.com/animesao) |
| nexa-format-bot | 142 |  |
| Nexa Agent | 90 |  |
| nexa agent | 36 |  |
| nexa-bot | 16 |  |
| arena-ai-coding-agent[bot] | 1 |  |

<!-- END CONTRIBUTORS -->

<!-- BEGIN CONTRIBUTORS -->

| Contributor | Commits | GitHub |
|-------------|---------|--------|
| arena | 233 |  |
| animesao | 219 | [animesao](https://github.com/animesao) |
| nexa-format-bot | 142 |  |
| Nexa Agent | 90 |  |
| nexa agent | 36 |  |
| nexa-bot | 16 |  |
| arena-ai-coding-agent[bot] | 1 |  |

<!-- END CONTRIBUTORS -->
