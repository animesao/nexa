# Cardinal through `nexa install` — test repository

This directory contains the Nexa package manifest for **Cardinal** and a ready-to-use
**test repository** (`test-repo/`) that you can add to a local Nexa client.

## Files

| File | Purpose |
|------|---------|
| `package.toml` | Nexa schema-1 manifest for `cardinal` v2.5.0 |
| `flake.lock` | Locked flake inputs for reproducible build |
| `test-repo/` | Unsigned repository tree (local, file://) |

## Manifest

```toml
schema = 1

[package]
id = "cardinal"
name = "Cardinal"
version = "2.5.0"
description = "Daemonless Linux OCI container runtime"
license = "Apache-2.0"
...
[build]
backend = "nix"
flake = "github:animesao/cardinal/497f53779d4e734fe371ecb495613cb22e5b2df3"
attribute = "cardinal"
```

- **Package ID:** `cardinal` — no dots, passes `PackageId` validation
- **Backend:** `nix` only — Nix required on the target machine
- **Flake:** pinned to full 40-char revision `497f537…`
- **Channel:** `testing`
- **Systems:** `x86_64-linux`, `aarch64-linux`

## Using the test repository

On a host with **Nexa CLI installed** (compiled from this repo) and **Nix available**:

```bash
# 1. Register the test repository (unsigned — trust on first use)
nexa repo add cardinal-test file://$(pwd)/contrib/nexa/test-repo --trust-on-first-use

# 2. Sync metadata
nexa sync cardinal-test

# 3. Check that cardinal is visible
nexa search cardinal
nexa info cardinal

# 4. Dry-run install
nexa install cardinal --dry-run

# 5. Install for real (requires Nix)
nexa install cardinal

# 6. Verify the binary
cardinal version

# 7. Verify installation integrity
nexa verify

# 8. Uninstall
nexa remove cardinal
```

## Limitations of this test path

- **Unsigned repository** — `test-repo/` has empty `signature` fields. Use `--trust-on-first-use` on `repo add`. Do not use this for production.
- **Local file:// URL** — the repository lives at `file:///abs/path/contrib/nexa/test-repo`. Clients must have filesystem access to this path.
- **Channel `testing`** — the package is in `testing`, not `stable`. Clients must allow the `testing` channel (it is enabled by default when you add the repo).
- **Nix required** — `backend = "nix"` means `nexa install cardinal` builds via the Nix flake. The target machine must have Nix installed.
- **Build not performed here** — this environment has no Nix, so `nexa publish build` was not run. The `publication.json` record and `nar` artefact are absent from `test-repo/`. A full publication requires `nexa publish build` + `nexa publish publish` with the repository owner's TUF signing keys.

## Publishing to a real signed catalog

To make `nexa install cardinal` available to general users:

1. Repository owner copies `package.toml` + `flake.lock` into their repository tree.
2. Owner runs on a Nix host:
   ```
   nexa publish validate package.toml
   nexa publish build package.toml
   nexa publish publish package.toml --repository <repo> --key-dir <keys>
   ```
3. Owner publishes the repository tree over HTTPS.
4. Users add it:
   ```
   nexa repo add nexa-official https://<repo-url>/ --root-key <fingerprint>
   nexa sync nexa-official
   nexa install cardinal
   ```

The owner must provide the root key fingerprint through a trusted channel (see `docs/security/key-management.md`). No production keys are generated or stored here.
