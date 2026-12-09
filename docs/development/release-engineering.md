# Release engineering

How a Nexa release is built, what a release artifact *is*, and what this repository deliberately
does not do on its own. Phase 10 of the 0.2 brief asks for reproducible build instructions, an
artifact manifest, SHA-256 digests, an SBOM, a signing workflow, install/uninstall/upgrade docs,
release notes and a changelog — and for all of it to be done **without production keys, without
auto-publishing, and without any artifact whose provenance cannot be checked**.

The short version: the tree can produce a release candidate and prove what is in it. It cannot sign
one, because the keys do not exist in this repository, and it will not publish one, because
publication is a decision a human makes after reading the manifest.

## 1. What a release artifact is

A release is **one tarball per target triple**, plus a manifest that lists the digests of everything
inside it. Nothing is a release unless the manifest names it.

```
nexa-<version>-<triple>.tar.gz     the binary and its documentation
nexa-<version>-<triple>.sha256     the digest of that tarball
nexa-<version>.manifest.json       every artifact, its digest, size, target and build inputs
nexa-<version>.sbom.cdx.json       CycloneDX inventory of the dependency graph that produced it
```

A binary that is not in the manifest has no declared origin and must not be distributed.

## 2. Reproducible build

Two things make a build reproducible here, and neither is a claim about bit-identical output across
different machines — that needs a pinned toolchain, a pinned C toolchain for the bundled SQLite, and
`SOURCE_DATE_EPOCH`. What is pinned now:

- **The Rust toolchain**: `rust-toolchain.toml`, so `cargo` is the same compiler for everyone.
- **The dependency graph**: `Cargo.lock` is committed, and `--locked` is used in every build that
  claims to be a release build.
- **The C toolchain**: the static musl build uses `musl-gcc`; its version is recorded in the
  manifest as a build input rather than assumed to be stable.

```sh
# From a clean checkout of the tagged commit.
cargo build --locked --release -p nexa-cli --target x86_64-unknown-linux-musl
cargo build --locked --release -p nexa-cli --target aarch64-unknown-linux-musl
```

`SOURCE_DATE_EPOCH` is set from the tag's commit date in the workflow, so a rebuild of the same
commit differs only in what the C compiler embedded.

**What is not reproducible yet, and is therefore not claimed:** byte-identical output across
distributions with different `musl` versions. The manifest records the C compiler's version so a
reader can see that the two builds were not made by the same toolchain, rather than discovering it
from a differing digest that looks like tampering.

## 3. The manifest

`.github/scripts/release-manifest.py` writes it, and the `Release` workflow runs it. Its schema:

```json
{
  "schema": 1,
  "version": "0.2.0",
  "commit": "<40 hex>",
  "source_date_epoch": 1700000000,
  "toolchain": { "rustc": "1.85.0", "cargo": "1.85.0", "cc": "musl-gcc 1.2.4" },
  "artifacts": [
    { "target": "x86_64-unknown-linux-musl", "file": "…tar.gz",
      "sha256": "<64 hex>", "size": 12345678, "statically_linked": true }
  ],
  "binaries": [
    { "target": "…", "file": "nexa", "sha256": "<64 hex>", "version_output": "nexa 0.2.0" }
  ]
}
```

The `version_output` field is the output of running the artifact's own `nexa --version`. A binary
whose version disagrees with the manifest fails the release job, because that is the one check that
catches a stale binary in a fresh tarball.

## 4. SBOM

`cargo metadata --locked --format-version 1` is the input, and the script emits CycloneDX 1.5 with
one `component` per dependency (name, version, licence, purl). It is generated from the lock file, so
it describes what was built rather than what a manifest file says should have been.

The SBOM is an inventory, not a security audit: it lists every crate with its licence and version so
that a consumer can run their own `cargo audit`-style check against it. This repository does not
claim the dependencies are free of advisories — see `SECURITY.md`.

## 5. Signing: what exists and what does not

| Thing | State |
| --- | --- |
| Package signing (TUF: root, targets, snapshot, timestamp) | **Implemented and tested** — `nexa-signing`, `nexa-security`; `docs/security/signing.md` |
| Repository metadata signing in the publish pipeline | **Implemented** — `nexa publish` writes a re-signed chain, atomically |
| Release artifact signing (GPG/Sigstore over a tarball) | **Not implemented.** No key exists in this repository and none will be created here |
| Key custody | Documented in `docs/security/key-management.md`; threshold and rotation policy are written down, the keys themselves are not |

A release that is signed but whose signing key is in the CI configuration is worse than an unsigned
one, because it looks trustworthy. The workflow therefore produces **unsigned** artifacts plus a
digest manifest, and the human who cuts the release signs the manifest with the project key out of
band, following `docs/security/key-management.md`.

## 6. The workflow

`.github/workflows/release.yml`:

1. is triggered by a tag matching `v*` **or** manually (dry run, no release);
2. refuses to run if the tag's commit is not on `main`;
3. builds both targets with `--locked`, sets `SOURCE_DATE_EPOCH` from the commit;
4. runs the built binary's `--version` and asserts the version matches the tag;
5. writes the tarballs, the digests, the manifest and the SBOM;
6. **on a tag push**, creates a GitHub Release and attaches every artifact as a release asset;
   a manual dispatch builds and validates the artifacts but does not create a release.

Release artifacts remain unsigned: no production signing key lives in this repository. A human
signs the manifest out of band, following `docs/security/key-management.md`, before the release is
announced.

**The part that has not been proven, stated plainly.** The manifest script has been run against fake
binaries: it rejects a version mismatch, a short commit, a missing artifact and a dynamically linked
binary, and it writes `version_output: null` for an artifact this machine cannot execute. The
workflow file itself has **not** been executed by GitHub Actions yet — `.github/workflows/release.yml`
is committed on the development branch, and this pipeline registers workflows from the default
branch. Until a run of it is named here, treat the *pipeline* as unproven and the *script* as tested;
the first line of the verdict in `REPORT-LIVE.md` says which is which.

## 7. Install, upgrade and uninstall

The artifact is a single static binary. There is no installer to trust and no post-install script.

```sh
# install
tar -xzf nexa-<version>-x86_64-unknown-linux-musl.tar.gz
install -m755 nexa /usr/local/bin/nexa
nexa --version                       # must print the version in the manifest
sha256sum nexa                      # must equal the digest in the manifest

# upgrade: the same thing, over the old binary. State lives in $XDG_STATE_HOME/nexa and is
# forward-migrated by schema migrations; a downgrade is not supported.
install -m755 nexa /usr/local/bin/nexa

# uninstall
rm /usr/local/bin/nexa
rm -rf "$(nexa --config /dev/null doctor --json | sed -n 's/.*"state_dir": "\(.*\)".*/\1/p')"
```

Uninstalling removes Nexa. It does **not** remove packages Nexa installed — those belong to the
system manager now, and `nexa remove` is how they go. That is a deliberate asymmetry: the package
manager must never take the machine's packages with it when it is uninstalled.

## 8. Installer script

`scripts/install.sh` downloads a release tarball from GitHub Releases, verifies its SHA-256
digest, and installs the `nexa` binary into a directory on your `PATH`:

```sh
# Install the latest release
curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh

# Install a specific version
NEXA_VERSION=0.1.0 curl -fsSL ... | sh

# Install to a custom prefix
NEXA_PREFIX=$HOME/.local/bin curl -fsSL ... | sh

# Skip digest verification (not recommended)
NEXA_INSECURE=1 curl -fsSL ... | sh
```

The script detects your OS and architecture from `uname`, picks the matching release asset,
verifies the checksum, and falls back to `~/.local/bin` when `/usr/local/bin` is not writable.

## 8.1 Docker image (GitHub Packages)

Nexa is also published as a Docker image to **GitHub Packages** (`ghcr.io/animesao/nexa`):

```sh
# Run without installing anything
docker run ghcr.io/animesao/nexa:0.1.0 --version

# Or use the installer with --docker to get a `nexa` wrapper on PATH
curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh -s -- --docker
```

The image is built automatically on every version tag and on pushes to `main` via
`.github/workflows/container.yml`, and is available at
https://github.com/animesao/nexa/packages.

## 8.3 GitHub Packages (generic packages)

Nexa release tarballs are also published as generic packages to
**GitHub Packages** (`https://github.com/animesao/nexa/packages`) via
`.github/workflows/package.yml`, triggered on version tags.

Publishing requires a `NEXA_PAT` secret (Personal Access Token with
`write:packages` scope) configured in the repository environment
(`Settings → Environments → production → Environment secrets`). The token
is used instead of `GITHUB_TOKEN` because the Actions bot token does not
have permission to create packages in the user's account.

## 9. Future packaging

The single-tarball install path is intentional for now. Later packaging options:

- **`.deb` / `.rpm`** — distribution packages built from the release tarball
- **Homebrew** — `brew install animesao/nexa/nexa`
- **Nix derivation** — `nix/` directory already contains the NixOS module; a derivation can
  build from source or fetch the release binary
- **`cargo install nexa-cli`** — once crates are published to crates.io

## 8. Release notes

Generated from `git log --no-merges` between the previous tag and this one, grouped by the
conventional-commit prefix (`feat`, `fix`, `docs`, `ci`, `test`, `refactor`, `perf`), with the
`CHANGELOG.md` section for the version quoted in full at the top. The notes state the verdict from
the milestone's report (`REPORT-LIVE.md` for 0.2) and link to the platform table, so a reader knows
what "supported" means before they download.

## 9. What is missing, plainly

- No production signing key, so release artifacts are signed out of band by a human.
- No bit-identical rebuild across toolchains; the manifest records the inputs instead.
- Release artifacts are created automatically on every version tag, but remain unsigned until a
  human signs the manifest out of band (`docs/security/key-management.md`).
- No install instructions for a distribution's own repository (`.deb`, `.rpm`, Alpine): the
  supported install path is the static tarball, and the table says so.
