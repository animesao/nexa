# Cardinal through `nexa install` — full package database entry

Cardinal is now part of the Nexa package database. This directory contains
the recipe, a ready-to-use test repository, and the full install workflow.

## What was added

| Location | Purpose |
|----------|---------|
| `packages/cardinal/cardinal/package.toml` | Package manifest in the Nexa package database source tree |
| `packages/cardinal/cardinal/` | Source directory scanned by `scripts/generate-index.py` |
| `testing/index.json` | Generated channel index for `testing` (includes cardinal) |
| `repository.json` | Repository descriptor at repo root |
| `contrib/nexa/package.toml` | Copy of the manifest (recipe) |
| `contrib/nexa/flake.lock` | Locked flake inputs for reproducible build |
| `contrib/nexa/test-repo/` | Unsigned test repository (local, file://) |
| `scripts/install.sh` | Cross-distro Nexa installer (any Linux distribution) |

## Manifest (`packages/cardinal/cardinal/package.toml`)

```toml
schema = 1

[package]
id = "cardinal"
name = "Cardinal"
version = "2.5.0"
description = "Daemonless Linux OCI container runtime"
license = "Apache-2.0"
homepage = "https://github.com/animesao/cardinal"
source_url = "https://github.com/animesao/cardinal"

[compatibility]
systems = ["x86_64-linux", "aarch64-linux"]
min_nexa = "0.1.2"

[repository]
channel = "testing"

[build]
backend = "nix"
flake = "github:animesao/cardinal/497f53779d4e734fe371ecb495613cb22e5b2df3"
attribute = "cardinal"

[metadata]
maintainer = "animesao <animesao@users.noreply.github.com>"
categories = ["system", "development"]
keywords = ["container", "oci", "runtime", "linux"]
definition_license = "Apache-2.0"
```

- **Package ID:** `cardinal` — no dots, passes `PackageId` validation
- **Backend:** `nix` only — Nix required on the target machine
- **Flake:** pinned to full 40-char revision `497f537…`
- **Channel:** `testing`
- **Systems:** `x86_64-linux`, `aarch64-linux`

---

## Part 1: Install Nexa on any distribution

`scripts/install.sh` now works on any Linux distribution. Methods (tried in order):

1. **Native package manager** — `apt`, `dnf`, `pacman`, `apk`, `xbps`, `zypper`, `emerge`
2. **Pre-built binary** — static musl binary from GitHub Releases (runs on any glibc/musl distro)
3. **Docker wrapper** — `ghcr.io/animesao/nexa`
4. **Source build** — `cargo build --release` from this repository

```bash
# Auto-detect best method for your distro
curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh

# Or with Nix (needed for nexa install <package>)
curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh -s -- --with-nix

# Force a specific method
sh install.sh --binary
sh install.sh --source
sh install.sh --docker
```

Environment overrides: `NEXA_VERSION`, `NEXA_PREFIX`, `NEXA_TARGET`, `NEXA_INSECURE`

---

## Part 2: Install cardinal via Nexa

On a host with **Nexa CLI installed** and **Nix available**:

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

Or use the official package database (after it is published to a signed HTTPS repository):

```bash
nexa repo add nexa-official https://<repository-url>/ --root-key <fingerprint>
nexa sync nexa-official
nexa install cardinal
```

---

## Limitations

- **Unsigned test repository** — `test-repo/` has empty `signature` fields. Use `--trust-on-first-use`. Not for production.
- **Channel `testing`** — cardinal is in `testing`, not `stable`.
- **Nix required** — `backend = "nix"` means `nexa install cardinal` builds via the Nix flake. The target machine must have Nix installed (`install.sh --with-nix` handles this).
- **Build not performed here** — this environment has no Nix, so `nexa publish build` was not run. The `publication.json` record and `nar` artefact are absent from `test-repo/`. A full signed publication requires `nexa publish build` + `nexa publish publish` with the repository owner's TUF signing keys.

## Publishing to a real signed catalog

Repository owner:

1. Copies `package.toml` + `flake.lock` into their repository tree.
2. Runs on a Nix host:
   ```
   nexa publish validate package.toml
   nexa publish build package.toml
   nexa publish publish package.toml --repository <repo> --key-dir <keys>
   ```
3. Publishes the repository tree over HTTPS.
4. Provides the root key fingerprint through a trusted channel (see `docs/security/key-management.md`).

No production keys are generated or stored here.
