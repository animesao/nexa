# nexa-manifest

The Nexa Package Manifest (`package.toml`) is Nexa's own package metadata format. It is
deliberately *not* a Nix file: it describes the software and its pinned build inputs in a
backend-neutral way, so a different backend could consume the same manifest.

## Design points

- **Program metadata and build instructions are separate tables** (`[package]` vs `[build]`).
- **Every build input is pinned.** A flake reference without an immutable revision is
  rejected; `nexa-manifest` will not emit a manifest that cannot be reproduced.
- **Unknown fields are rejected** (`deny_unknown_fields`), so a typo fails loudly instead of
  being silently ignored.
- **Schema versioning**: `schema = 1` today. Older Nexa refuses newer schemas with a clear
  error rather than guessing.

See `docs/package-format/manifest.md` and `schemas/package.schema.json`.

```rust
use nexa_manifest::Manifest;
let m = Manifest::from_toml_str(include_str!("../tests/fixtures/firefox.toml"))?;
assert_eq!(m.package.id.as_str(), "firefox");
# Ok::<(), nexa_manifest::ManifestError>(())
```
