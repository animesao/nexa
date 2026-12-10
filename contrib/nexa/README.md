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
| `scripts/install.sh` | Cross-distro Nexa installer — auto-installs nexa + Nix + cardinal |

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

## One-command install (minimum setup)

Run this on any Linux distribution. It installs **nexa**, **Nix**, registers the
Cardinal repository, syncs metadata, and installs **cardinal** — all
automatically:

```bash
curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh
```

That's it. No manual repository registration, no manual sync, no manual
package install. The script detects your distro, picks the best install method
(native package manager → static binary → Docker → source), installs Nix
(required by cardinal's nix backend), then sets up cardinal end-to-end.

### Options

| Flag | Effect |
|------|--------|
| `--no-cardinal` | Install nexa only, skip cardinal setup |
| `--no-nix` | Skip Nix installation (cardinal won't work without it) |
| `--source` | Build nexa from source instead of downloading a binary |
| `INSTALL_CARDINAL=0` | Same as `--no-cardinal` (env var) |
| `INSTALL_NIX=0` | Same as `--no-nix` (env var) |

Examples:

```bash
# nexa + Nix + cardinal (default)
curl -fsSL ... | sh

# nexa only
curl -fsSL ... | sh -s -- --no-cardinal

# build from source, skip Nix
curl -fsSL ... | sh -s -- --source --no-nix

# custom install directory
NEXA_PREFIX=$HOME/.local/bin curl -fsSL ... | sh
```

---

## Manual install (step by step)

If you prefer to do it yourself:

```bash
# 1. Install nexa (any distro)
curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh -s -- --no-cardinal

# 2. Make sure nexa is on PATH
export PATH="$PATH:$HOME/.local/bin"

# 3. Install Nix (required for cardinal)
curl -L https://nixos.org/nix/install | sh -s -- --no-daemon
. $HOME/.nix-profile/etc/profile.d/nix.sh

# 4. Register the Cardinal repository
nexa repo add cardinal-test https://github.com/animesao/nexa/ --trust-on-first-use

# 5. Sync metadata
nexa sync cardinal-test

# 6. Install cardinal
nexa install cardinal

# 7. Verify
cardinal version
nexa verify

# 8. Uninstall
nexa remove cardinal
```

---

## Using the local test repository

If you have cloned this repository and want to use the local unsigned
test repository instead of the public HTTPS one:

```bash
nexa repo add cardinal-test file://$(pwd)/contrib/nexa/test-repo --trust-on-first-use
nexa sync cardinal-test
nexa install cardinal
```

---

## Limitations

- **Unsigned test repository** — `test-repo/` has empty `signature` fields.
  Use `--trust-on-first-use`. Not for production.
- **Channel `testing`** — cardinal is in `testing`, not `stable`.
- **Nix required** — `backend = "nix"` means `nexa install cardinal` builds
  via the Nix flake. The target machine must have Nix installed.
  The installer handles this automatically with `--with-nix` (default).
- **Build not performed here** — this environment has no Nix, so
  `nexa publish build` was not run. The `publication.json` record and
  `nar` artefact are absent from `test-repo/`. A full signed publication
  requires `nexa publish build` + `nexa publish publish` with the
  repository owner's TUF signing keys.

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
4. Provides the root key fingerprint through a trusted channel
   (see `docs/security/key-management.md`).

No production keys are generated or stored here.
