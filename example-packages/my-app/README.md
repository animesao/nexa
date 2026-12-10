# My App — example Nexa package

Example of a complete Nexa package: `package.toml` + `flake.nix` + source.

## How to publish

1. Validate the manifest:
   ```bash
   nexa build lint package.toml
   ```

2. Build with Nix:
   ```bash
   nix build .#my-app
   ```

3. Publish to your repository (via `nexa-publish-core` Rust API or `nexa publish` when available):
   ```rust
   publish(&keys, &PublishRequest {
       repository: &repo,
       manifest_text: &text,
       channel: Channel::Testing,
       published_by: "you".into(),
       outputs: vec![],
       derivation: None,
   }, &ExpiryPolicy::default())?;
   ```

4. Promote to `stable`:
   ```rust
   promote(&keys, &repo, "my-app", "1.0.0", Channel::Testing, Channel::Stable, &policy)?;
   ```

5. Users install:
   ```bash
   nexa repo add my-repo https://your-repo/ --root-key <fingerprint>
   nexa sync my-repo
   nexa install my-app
   ```

## Multi-backend (future)

When schema 2 variant selection is connected to `nexa install`, add variants for `apt` and `pacman` alongside `nix` in `package.toml` (see `docs/development/adding-packages.md` → "Мультибэкенд").
