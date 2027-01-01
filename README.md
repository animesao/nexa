# Nexa Package System

Nexa is an independent package manager for Linux distributions. It has two backend families: a Nix
backend that reuses the Nix store, NAR archives and binary caches, and a set of native backends that
drive the package manager your distribution already ships (apt, dnf, pacman, zypper, apk, xbps,
portage), plus optional Flatpak, Snap and AppImage integration.

Nexa does not replace your distribution's package manager, and it does not need Nix. On a Debian
machine it can use apt; on a NixOS machine it uses Nix; the core is distribution-independent and
each backend is an adapter behind one trait.

## Releases

Nexa is versioned with Semantic Versioning. The current release is **0.1.11**.

Releases are published on [GitHub Releases](https://github.com/animesao/nexa/releases) and are also
available as packages on [GitHub Packages](https://github.com/animesao/nexa/packages):

| Release | Tag | GitHub Release | GitHub Packages (generic) | Docker image |
|---------|-----|----------------|---------------------------|--------------|
| 0.1.2 | `v0.1.2` | assets attached | `generic/nexa:0.1.2` | `ghcr.io/animesao/nexa:0.1.2` |
| 0.1.1 | `v0.1.1` | assets attached | `generic/nexa:0.1.1` | `ghcr.io/animesao/nexa:0.1.1` |
| 0.1.0 | `v0.1.0` | assets attached | `generic/nexa:0.1.0` | `ghcr.io/animesao/nexa:0.1.0` |

Every release tag produces:

* `nexa-<version>-x86_64-unknown-linux-gnu.tar.gz` — release tarball with the `nexa` binary and docs
* `nexa-<version>-x86_64-unknown-linux-gnu.sha256` — SHA-256 digest of the tarball
* `nexa-<version>.manifest.json` — digest manifest (per artifact: SHA-256, size, `file` verdict, the artifact's own `--version`)
* `nexa-<version>.sbom.cdx.json` — CycloneDX SBOM generated from `Cargo.lock`

Release artifacts are **unsigned**; a human signs the manifest out of band, following
`docs/security/key-management.md`, before the release is announced.

## Installation

### From GitHub Releases (binary)

Download the tarball for your target, verify its SHA-256 digest, and install the `nexa` binary:

```bash
VERSION=0.1.2
TARGET=x86_64-unknown-linux-gnu
curl -fsSL "https://github.com/animesao/nexa/releases/download/${VERSION}/nexa-${VERSION}-${TARGET}.tar.gz" -o nexa.tar.gz
curl -fsSL "https://github.com/animesao/nexa/releases/download/${VERSION}/nexa-${VERSION}-${TARGET}.sha256" -o nexa.tar.gz.sha256
sha256sum -c nexa.tar.gz.sha256
tar -xzf nexa.tar.gz
install -m755 "nexa-${VERSION}-${TARGET}/nexa" /usr/local/bin/nexa
nexa --version
```

### Via the installer script

`scripts/install.sh` downloads a release tarball from GitHub Releases, verifies its SHA-256 digest,
and installs the `nexa` binary into a directory on your `PATH`:

```sh
# Install the latest release
curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh

# Install a specific version
NEXA_VERSION=0.1.2 curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh

# Install to a custom prefix
NEXA_PREFIX=$HOME/.local/bin curl -fsSL ... | sh

# Skip digest verification (not recommended)
NEXA_INSECURE=1 curl -fsSL ... | sh
```

### From GitHub Packages (Docker)

Nexa is also published as a Docker image to **GitHub Packages** (`ghcr.io/animesao/nexa`):

```sh
# Run without installing anything
docker run ghcr.io/animesao/nexa:0.1.2 --version

# Or use the installer with --docker to get a `nexa` wrapper on PATH
curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh -s -- --docker
```

The image is built automatically on every version tag and on pushes to `main` via
`.github/workflows/container.yml`, and is available at
https://github.com/animesao/nexa/packages.

### From GitHub Packages (generic packages)

Release tarballs are also published as generic packages to
**GitHub Packages** (`https://github.com/animesao/nexa/packages`) via
`.github/workflows/package.yml`, triggered on version tags.

## The Nix path

Nexa reuses the
Nix store, NAR archives and binary caches instead of reinventing content-addressed storage,
and adds its own layer above them - a declarative `package.toml` manifest, signed repository
channels, a resolver, transactional profile changes, generations with rollback, and a CLI
that treats the user's profile as a first-class object.

It is *not* a wrapper around `nix-env`. Nexa has its own package format, its own repositories,
its own resolution rules and its own safety model. Nix is an implementation detail kept behind
one trait — which is exactly why the native backends could be added without rewriting the rest.

```
package.toml  ──►  repository index  ──►  resolver  ──►  plan  ──►  transaction  ──►  profile
   (data)          (signed, HTTPS)      (versions,   (review-  (build first,     (generation,
                                          conflicts)   able)      apply once)       rollback)
```

## Status

Nexa is pre-1.0 and incomplete. This table is the honest state of the tree, not a wish list:

| Component | State |
| --- | --- |
| `nexa-manifest` - `package.toml` model, validation, JSON Schema | implemented, tested |
| `nexa-security` - ed25519 signatures, TUF metadata, archive safety | implemented, tested |
| `nexa-network` - HTTP client: retries, timeouts, caching headers, size limits | implemented, tested |
| `nexa-repository` - signed indexes, local registry, cached fetching | implemented, tested |
| `nexa-platform` - os-release/arch/libc/init/privilege detection, manager discovery | implemented, tested against fake machines and eight real containers |
| `nexa-backend` - the `PackageBackend` and `SystemBackend` contracts, capabilities, process runner | implemented, tested |
| `nexa-backend-nix` - Nix adapter over documented CLIs | implemented, tested against a scripted `nix` |
| `nexa-backend-native` - apt, dnf, pacman, zypper, apk, xbps, portage adapters | implemented; apt `supported`, the rest `partial` (see the support table) |
| `nexa-backend-apps` - Flatpak, Snap, AppImage | implemented; Flatpak/AppImage `partial`, Snap `experimental` |
| `nexa-resolver` - versions, dependency order, conflicts, reproducibility | implemented, tested |
| `nexa-router` - picks the variant, backend and identifier, with the reason every other variant lost | implemented, tested |
| Schema-2 `[[variants]]` and variant selection with explanations | implemented and tested; `nexa install`, `remove` and `upgrade` route through `nexa-router` |
| `nexa-source` - the third contract: search and rank candidates from several sources | implemented, tested |
| `nexa-source-nix`, `nexa-source-aur`, `nexa-source-github`, `nexa-source-catalogue` - source adapters | implemented; tested against fixtures and scripted tools |
| `nexa-exec` - executes a routed change and records only what the backend confirmed | implemented, tested against scripted backends |
| `nexa-state` - SQLite history, migrations | implemented, tested |
| `nexa-profiles` - profile layout, status, drift reporting | implemented, tested |
| `nexa-transaction` - build-then-apply engine, dry runs, history | implemented, tested |
| `nexa-signing` - keys, signed chains, rotation plans, atomic metadata writes | implemented, tested |
| `nexa-publish-core` - publication pipeline, promotion | implemented, tested |
| `nexa-sync` - verified repository synchronisation, first-use trust | implemented, tested |
| `nexa-system` - NixOS generations, declaration, rebuild plan | implemented, tested |
| `nexa-cli` - the `nexa` command | implemented, tested end to end through the real binary |
| `nexa platform`, `nexa backend list\|info\|doctor\|forget` | implemented, tested end to end; asserted inside eight distribution containers in CI |
| `nexa source list\|info\|search`, `nexa resolve` - cross-source candidates with every refusal explained | implemented, tested; `resolve` installs nothing |
| `nexa sync`, `nexa repo add` - remote repositories with pinned roots | implemented, tested end to end over `file://` |
| `nexa system status/plan/generations/rebuild/rollback` | implemented, tested against a fake NixOS profile layout |
| NixOS module (`nix/modules/nexa.nix`) | implemented; 24 evaluation cases and a booted VM test, green in CI |
| Release packaging (GitHub Releases, GitHub Packages, Docker) | **implemented** — releases published up to v0.1.11; artifacts on GitHub Releases and Packages; Docker images on ghcr.io |
| `nexa-build` (in `apps/nexa-cli` as a second binary), builder tooling (`init`/`validate`/`build`/`test`/`inspect`) | implemented; `init`/`validate`/`inspect` have end-to-end tests, `test` needs a real backend |
| `pkgs.nexa` Nix derivation (`nix/packages/nexa.nix`) | implemented; its syntax is parsed in CI, not built in CI yet |
| Nexa Center (Qt/QML GUI) | **not started**, by design (needs a stable API first) |

Cross-distribution support has its own documents: `docs/cross-distribution/` — architecture, the
platform support table (with the evidence behind each status), the backend API, package formats and
variants, security, testing, and installation. The audit that preceded the work is
`docs/cross-distribution/audit.md`.

No command that is advertised in the roadmap exists in a stub form: a command appears when it
works. See `ROADMAP.md` for the phase plan and `DECISIONS.md` for the choices already made.

## Using it

`nexa` installs packages from a repository into a user profile. No command writing to a user
profile needs root or touches your NixOS configuration; the `nexa system` commands are the only
ones that affect the system, and they only run a reconfiguration you asked for explicitly.

```bash
nexa search browser           # find packages by id, name or summary
nexa info firefox             # the manifest of the version this machine would get
nexa install firefox          # resolve, build, then switch the profile once
nexa list                     # what the backend really has installed
nexa history                  # every operation, including the ones that failed
nexa rollback --generation 3  # go back to an earlier profile generation
nexa verify                   # do the store paths still match, and does the profile drift?
nexa doctor                   # is this machine able to install anything at all?

nexa repo add mine https://packages.example.org/ --root-key <fingerprint>
nexa sync mine                # verify a remote repository into a local copy
nexa search browser --json    # answers now come from the verified copy, offline included
nexa update                   # refresh package metadata; changes no installed package
nexa source list              # which sources this build knows, and what each can do
nexa resolve browser          # rank candidates from several sources, explain every refusal

nexa system plan              # what a NixOS rebuild would change (needs services.nexa)
nexa system rebuild --switch  # reconfigure NixOS from configuration.nix, with your consent
```

Every command also accepts `--json` for machine-readable output, `--profile NAME` to pick a
profile, and `--config PATH` to read a specific configuration file. Exit codes are stable:
`0` success, `1` a problem you can fix, `2` a malformed command line, `3` an internal failure
(for example a corrupt state database).

```toml
# ~/.config/nexa/config.toml - every key is optional
channel = "stable"          # what the resolver prefers
profile = "default"
keep_generations = 10

[paths]
state_dir = "/home/you/.local/state/nexa"
registry  = "/srv/nexa-registry"   # the package source this release reads

[backend]
nix_binary = "nix"          # must be Nix >= 2.19
command_timeout_secs = 1800

[policy]
allow_unfree = false        # unfree licences are refused unless you say otherwise
allow_community = false
allow_channels = ["testing"]
```

A failed build never touches the profile: the transaction engine realises every derivation
first and only then makes a single profile switch. History records the failure, so `nexa
history` shows what was attempted and `nexa rollback` still returns to the last good
generation.

`nexa upgrade` without an argument re-resolves every installed package; with one it upgrades
just that package. `nexa clean` runs the backend's garbage collection after listing what it
would free, and `nexa verify` records its result as an operation like any other command.

## Design rules

1. **Layered, not monolithic.** Each crate has one responsibility and a README that states it.
   The backend is swappable; the CLI is a thin shell over library calls.
2. **No fictitious implementations.** No `TODO` where logic belongs, no command that prints
   fake output, no test claimed as passing without a recorded run.
3. **No `unsafe`, no `unwrap` outside tests, no warnings suppressed.** The workspace denies
   `unsafe_code`, and CI runs `fmt`, `check`, `test` and `clippy` with `-D warnings`.
4. **Subprocesses are structured.** Arguments are vectors, never shell strings; every child
   has a timeout and is killed with its process group.
5. **Nothing destructive happens implicitly.** No automatic `sudo`, no bootloader or partition
   changes, no editing of the user's NixOS configuration, no overwriting existing files.
6. **Security is explicit.** HTTPS is not authenticity: repository metadata is TUF-signed and
   artefacts are digest-pinned inside signed metadata. See `docs/security/threat-model.md`.
7. **Nix stays behind the adapter.** Only documented Nix CLI output is parsed, the supported
   version is pinned, and experimental interfaces are isolated in `nexa-backend-nix`.

## Building

Requires Rust 1.85 or newer (the pinned toolchain is 1.91.0 in `rust-toolchain.toml`).

```bash
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo test  --workspace --all-targets
cargo clippy --workspace --all-targets
```

These four commands are the quality gate; CI runs exactly them on every push.

## Publishing and CI

Three workflows run on version tags (`v*`) and/or pushes to `main`:

- `.github/workflows/release.yml` — builds both musl targets with `--locked` and a pinned
  `SOURCE_DATE_EPOCH`, writes the tarballs, digests, manifest and SBOM, then creates a GitHub
  Release and attaches every artifact.
- `.github/workflows/package.yml` — publishes the release tarball as a generic package to
  GitHub Packages (`https://github.com/animesao/nexa/packages`).
- `.github/workflows/container.yml` — builds the Docker image from `Dockerfile` and pushes it to
  `ghcr.io/animesao/nexa`; also pushed on every push to `main` as `:main` and `:latest`.
- `.github/workflows/publish-package.yml` — example workflow for publishing your own package
  to a Nexa repository (manual dispatch).

See `docs/development/release-engineering.md` for the full release engineering story
(installer, Docker, GitHub Packages, and the `NEXA_PAT` requirement),
`docs/development/publishing.md` for the publication pipeline, and
`docs/development/adding-packages.md` for a complete guide to publishing your own package
to a Nexa repository.

## Publishing your own package to Nexa

Any developer can publish a package so users can install it with `nexa install <your-package>`.

### Start here

See `QUICK_START_PACKAGE.md` — a 10-minute step-by-step guide from idea to `nexa install`.

### Two publication options

**Option A — Publish to the `animesao/nexa` repository (recommended)**

The **https://github.com/animesao/nexa** repository serves as the central hub for Nexa packages.
The package database is hosted via GitHub Pages at **https://animesao.work.gd/nexa/**.
Publish there so all users can find and install your package:

1. Fork `https://github.com/animesao/nexa`
2. Add your package to `packages/<vendor>/<package>/`
3. Send a Pull Request
4. Maintainers review and merge — the bot regenerates `index.json` automatically
5. Your package becomes available to everyone via `https://animesao.github.io/nexa/`

See `docs/development/adding-packages.md` for the full flow.

**Option B — Publish to your own repository**

Publish to your own HTTPS repository. Users connect with `nexa repo add`.

See `docs/development/adding-packages.md` for the full process.

---

Example packages:
- `example-packages/my-app/` — single-backend Nix package
- `example-packages/my-app-multi/` — multi-backend schema 2 template
- `example-packages/org-package-template/` — template for nexa-linux organization

Multi-backend packages (Nix + apt + pacman + your Nexa) use schema 2 with `[[variants]]`.
See `example-packages/my-app-multi/package.toml` for a template.

## Documentation

- `docs/architecture/overview.md` - crate responsibilities and data flow
- `docs/package-format/manifest.md` - the `package.toml` format, field by field
- `docs/package-format/repository.md` - channels, index format, signing
- `docs/architecture/repository-architecture.md` - repository layout, metadata chain, channels
- `docs/architecture/security-model.md` - the three signatures and what each one proves
- `docs/architecture/nixos-integration.md` - the module, `nexa system`, and its limits
- `docs/security/threat-model.md` - assets, adversaries, mitigations
- `docs/security/trust-model.md`, `docs/security/key-management.md`, `docs/security/signing.md`
- `docs/development/workflow.md` - how to add a crate, a field, or a command
- `docs/development/publishing.md`, `docs/development/repository-setup.md`, `docs/development/testing.md`
- `docs/development/adding-packages.md` — how to add your own package to a Nexa repository (manifest, validation, build, publish, sync, install)
- `docs/rfcs/` - the architecture decisions of record
- `ROADMAP.md`, `DECISIONS.md`, `CHANGELOG.md`

## Enabling GitHub Pages for the package database

The package database (repository.json, stable/index.json, testing/index.json, packages/)
is served via GitHub Pages from the `animesao.github.io` repository at
**https://animesao.work.gd/nexa/** (also available at
**https://animesao.github.io/nexa/**).

To enable it:

1. Go to **Settings → Pages** in the `animesao.github.io` repository
2. Make sure **Build and deployment → Source** is set to your website branch (e.g. `main`)
3. The `deploy-package-db.yml` workflow will create a `/nexa/` subdirectory with package files

The `deploy-package-db.yml` workflow automatically copies the package database files
to the `/nexa/` subdirectory of `animesao.github.io` on every push to `main`. Users can
then connect with:

```bash
nexa repo add nexa-linux https://animesao.work.gd/nexa/ --root-key <fingerprint>
nexa sync nexa-linux
nexa install <package>
```

## Licence

Apache-2.0 OR MIT.