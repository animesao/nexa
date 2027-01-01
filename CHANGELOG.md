# Changelog

All notable changes to the Nexa Package System are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the
project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.12]

### Added

* **`nexa-build`** — the package author's loop, a second binary in `apps/nexa-cli`:
  `init <name>` writes `package.toml` and a pinned `flake.nix` into a new directory;
  `validate`, `build` and `inspect` reuse the `nexa publish` pipeline and never touch keys;
  `test` builds the package, installs it into a throwaway profile with the transaction engine,
  then removes it, and leaves the real profile and state store alone.
* **`pkgs.nexa`** — `nix/packages/nexa.nix` builds the workspace CLI with
  `rustPlatform.buildRustPackage` against `Cargo.lock`. `Cargo.lock` is now part of the tree for
  that.
* `nexa-build inspect` and `nexa publish inspect` show the recorded build outputs and their
  recorded size (not a Nix closure size).
* `apps/nexa-cli/tests/docs.rs` fails when the README version drifts from `Cargo.toml`, or when
  a workspace crate is missing from `README.md` or `docs/architecture/overview.md`.

### Changed

* `README.md`, `docs/architecture/overview.md`, `ROADMAP.md` and the NixOS installation notes now
  name the current version (0.1.12), the `nexa-router` / `nexa-exec` / `nexa-source*` crates and
  the routing that `nexa install`, `remove` and `upgrade` already use.

### Fixed

* **`nexa-build init` generated an invalid Nix attribute** — package ids with a
  hyphen produced `build.attribute = "hello-world"`, which failed manifest
  validation. The template now converts hyphens to underscores, prefixes a
  leading digit with `_`, and validates the manifest before writing it.
* **Package bot broke on its own changelog edit** — the bot rewrote
  `CHANGELOG.md` without staging it, so its rebase failed. It no longer edits
  the changelog, and rebase handling is safe when no rebase is in progress.
* **Pages deploy failed with a bare exit code** — the workflow now reports a
  clear error when the target repository cannot be cloned and handles an empty
  remote repository and non-fast-forward pushes.

## [0.1.11]

### Fixed

* **install.sh Nix multi-user install with existing nixbld group** — when the
  `nixbld` group already exists (e.g. GID 1001 on some Ubuntu systems), passes
  `NIX_BUILD_GROUP_ID` to the Nix installer so it reuses the existing group
  instead of failing with "build group nixbld already exists".

## [0.1.10]

### Fixed

* **install.sh syntax error on `/bin/sh`** — `sh <(curl ...)` process
  substitution is a bashism and fails under POSIX `sh` (dash on Ubuntu).
  Downloads the Nix installer to a temp file first, then runs `sh` on it,
  which works under any POSIX shell.

## [0.1.9]

### Fixed

* **install.sh Nix installation as root** — when run as root, creates the
  `nixbld` group and uses the multi-user Nix installer (`--daemon`) instead
  of single-user (`--no-daemon`), which fails as root with
  "group nixbld does not exist".

## [0.1.8]

### Fixed

* **install.sh digest verification** — SHA-256 check now compares hashes
  directly instead of using `sha256sum -c`, which failed because the downloaded
  file is saved as `nexa.tar.gz` but the digest references the original
  artifact name.
* **install.sh binary path** — the extracted directory inside the tarball does
  not include the leading `v` (e.g. `nexa-0.1.7-...` not `nexa-v0.1.7-...`);
  the install path now uses `version_no_v` to match.

## [0.1.7]

### Fixed

### Fixed

* **Non-fast-forward push rejection** — all workflows that commit to `main`
  (`build-package-db`, `contributors`, `deploy-package-db`, and the `nexa-linux`
  bot) now rebase before each push attempt and retry automatically, preventing
  push failures when remote `main` advances concurrently.

## [0.1.5]

### Changed

* **Package database URL** — `repository.json` `base_url` is now
  `https://animesao.work.gd/nexa/` (served from `animesao.github.io` under `/nexa/`).
  Users connect with `nexa repo add nexa-linux https://animesao.work.gd/nexa/`.
* **GitHub Pages deploy workflow** — `deploy-package-db.yml` now pushes package
  database files to `animesao.github.io/nexa/` with retry-on-conflict (rebase +
  up to 3 push attempts) to survive non-fast-forward rejections.
* **nexa-linux bot** — `nexa-bot.sh` now retries push with rebase (up to 2 attempts)
  when `origin/main` advances between fetch and push.

### Fixed

* **Non-fast-forward push rejection** — bot and deploy workflows now rebase before
  each push attempt and retry automatically, preventing `main -> main` push failures.

## [0.1.4]

### Added

* **Cardinal package** — `cardinal` (container runtime, v2.5.0, Nix backend) added
  to `packages/cardinal/cardinal/` with `package.toml`, `flake.lock` pinned to
  `497f53779d4e734fe371ecb495613cb22e5b2df3`, `testing/index.json`, and
  `contrib/nexa/test-repo/`.
* **More install architectures** — `scripts/install.sh` now supports
  `armv7l-unknown-linux-gnueabihf` and `powerpc64le-unknown-linux-gnu`, with a
  warning when pre-built binaries are unavailable for an architecture.
* **nexa-linux bot** — `.github/scripts/nexa-bot.sh` regenerates package database
  indexes on schedule (every 6h) and on demand, with auto-rebase and conflict
  resolution; `.github/workflows/nexa-bot.yml` triggers it.
* **Bot monitor** — `.github/workflows/nexa-bot-monitor.yml` creates a GitHub Issue
  when the bot workflow fails.
* **Installer tests** — `.github/workflows/installer-test.yml` tests `install.sh`
  on Debian, Ubuntu, Fedora, Alpine, and openSUSE containers.
* **Release verification** — `.github/workflows/release-verify.yml` downloads the
  release tarball, verifies its SHA-256 digest, and runs `nexa --version`.
* **Contributing guide** — `CONTRIBUTING-PACKAGES.md` documents how external
  developers add packages to the Nexa database.
* **GitHub Pages deployment** — `deploy-package-db.yml` deploys the package
  database to `animesao.github.io/nexa/` on every push to `main`.

### Changed

* **Install target fix** — `scripts/install.sh` uses `x86_64-unknown-linux-gnu`
  instead of `x86_64-unknown-linux-musl`, fixing 404 on release download.
* **`repository.json`** — `base_url` points to the GitHub Pages URL.

## [0.1.2]

### Added

* **Unified package candidate** (`nexa_source::UnifiedCandidate`): a source's `Candidate` plus a
  typed package type, immutable provenance, a four-state compatibility verdict and twelve optional
  metadata fields where `None` means unknown. Existing `Candidate` and all four adapters are
  unchanged.
* **Compatibility evaluation** against a machine, field by field, with the rule that an unstated
  requirement is neutral while "nothing confirmed" is `Unknown` — which is what makes a Nix or AUR
  candidate usable without calling an unknown artifact compatible.
* **Deterministic resolver** (`nexa_source::rank`): a total order over eight documented keys, with
  trust compared before version, and thirteen typed rejection reasons so nothing is dropped
  silently.
* **`nexa resolve <query>`**: ranks the candidates several sources offer and explains the choice,
  in text and `--json`. `--source` narrows to specific sources, `--prefer` reorders what the policy
  offers, and `--allow-untrusted` / `--allow-unknown-compatibility` relax the two overridable
  refusals. It installs nothing.

### Changed

* **`nexa source list|info` report `configured`, not `available`.** `Adapter::available()` answers
  from configuration alone — it is synchronous and does no I/O — so printing `available: yes` claimed
  a source worked when the only fact known was that it was set up. The column, the JSON field and the
  `info` line are now `configured`, and a note says it is not a reachability claim. The method keeps
  its name; `resolve` still asks every enabled source and reports the ones that fail.
* **`nexa resolve` accounts for sources it did not ask.** A source that does not support `search`
  (github, honestly) now appears in a new `skipped_sources` list with the missing capability, instead
  of disappearing. `nexa resolve foo --source github` used to exit 0 with an empty result, which read
  as "no such package"; it now fails and says the source cannot search. A source that answered and
  found nothing still succeeds, and a source that failed is still `failed_sources` - four outcomes,
  four different reports.
* **`validate_compatibility` is no longer advertised by any adapter.** It had no trait method and
  nothing implemented it — deciding whether a candidate fits is the resolver's job. Removed from all
  four descriptors; the enum variant is kept inert so an older `--json` document still parses. It now
  appears under "not supported" in `nexa source info`.

### Fixed

* The resolver's eighth ranking key was not a total order: it was `id@version`, which two catalogues
  can both produce, so two otherwise-equal candidates were ordered by the input order and reversing
  the input reversed the answer. It is now the provenance fingerprint followed by the identity.
  Found by a test that failed on CI, not by inspection.
* `nexa-source-nix` spawned a bare `nix` regardless of `[backend] nix_binary`, so a machine with a
  pinned path reported nixpkgs as unavailable while `nexa install` worked through the backend. The
  adapter now honours the configured binary.

Nothing has been released yet. This section records what exists in the tree, so it must only
list things that are implemented.

### Added

- **Where software comes from is now a first-class idea.** A new `nexa-source` crate defines the
  third contract the tree was missing — after the build backend and the system backend — with a
  capability vocabulary separate from `Capability` (D-047): a source that only searches does not
  pretend to be a package manager, and an operation it never claimed returns `unsupported` rather
  than doing nothing. Identifiers carry provenance (`nixpkgs:firefox` is not `pacman:firefox`, and
  `native:hello` does not parse at all), so "the same name" is never mistaken for "the same package".
- **Four sources.** Nixpkgs through the `nix` CLI (parsing all three `nix search --json` shapes the
  tool has had, and refusing an unrecognised one rather than showing a wrong table); the AUR through
  its RPC, with a PKGBUILD review that names fetched sources, privileged lines and missing checksums,
  and a build that cannot be planned as root (D-048); GitHub Releases, with asset selection by
  architecture, libc, glibc version and available manager rather than by filename, a token that
  cannot be printed or placed in a URL, and rate limits reported as such; and any Nexa catalogue,
  whose trust is derived from its signing keys rather than from what it calls itself (D-049).
- **`nexa source list|info|search`.** `list` states each source's trust and whether an install needs
  `--allow-untrusted`; `info` prints the capabilities a source does *not* have; `search` reports each
  source separately and names the ones it could not reach, so "no results" and "nothing was asked"
  are different output.
- **Downloads are verified.** A source's `download` returns the digest of what actually arrived
  beside the digest it published, and a mismatch is refused rather than warned about. "No digest to
  check" is reported as not verified.
- **A real install/verify/remove/upgrade lifecycle, proven on five distribution managers.** The
  `Platforms` workflow gained a `live` matrix that runs, inside `debian:12`, `ubuntu:24.04`,
  `fedora:40`, `archlinux`, `alpine:3.20` and `opensuse/tumbleweed`: a dry run that installs
  nothing, a real install confirmed against the manager's own listing, `nexa list`, `nexa verify`,
  a metadata refresh, an upgrade with nothing to do that is correctly *not* reported as a change, a
  real removal, and a refusal to remove a package Nexa never installed. apt, dnf, pacman, zypper and
  apk are now `supported` on the strength of that job; xbps and portage stay `partial` because no
  such entry exists for them.
- **`nexa update`**, which refreshes package metadata (Nexa's verified repositories and each native
  manager's own sources) and changes no installed package. One row per source, a non-zero exit when
  any source is not current, and no transaction across managers (D-044).
- **Release engineering.** `docs/development/release-engineering.md`, a `Release` workflow that
  builds both musl targets with `--locked` and a pinned `SOURCE_DATE_EPOCH`, and
  `.github/scripts/release-manifest.py`, which writes a digest manifest (per artifact: SHA-256, size,
  `file` verdict, the artifact's own `--version`) and a CycloneDX SBOM from the lock file. Nothing
  is signed and nothing is published from CI, by design.
- **aarch64 is executed**, not merely modelled: `Platforms` builds and tests natively on
  `ubuntu-24.04-arm` and runs the static ARM binary inside two containers.


- **Cross-distribution support (0.2).** Nexa now runs on ordinary Linux distributions and drives
  their own package managers, without replacing or reconfiguring them.
  - `nexa-platform`: `/etc/os-release` parsing, architecture and libc detection from the ELF
    interpreter, nine init systems plus none, root/`sudo`/`doas`, and manager discovery by probing
    each manager's programs and version. An unknown distribution is a value, not an error, and
    observed facts take precedence over `ID_LIKE`.
  - `nexa-backend`: a second contract, `SystemBackend`, for distribution package managers, plus a
    twelve-value `Capability` vocabulary that is the documented JSON contract.
  - `nexa-backend-native`: apt+dpkg, dnf (and dnf5 by alias), pacman, zypper, apk, xbps and portage,
    as one adapter frame and one spec table. Argv only (no shell anywhere), lock files reported and
    never removed, privilege checked before spawning, dry run only where a real flag exists, timeouts
    and structured errors, and a recovery journal for interrupted changes.
  - `nexa-backend-apps`: Flatpak (only from remotes the user configured; never `remote-add`), Snap
    (reported unavailable when snapd is not running, which is normal), and AppImage (digest-verified,
    stored in the user's own directory).
  - Manifest schema 2 with `[[variants]]` for nexa/nix/native/flatpak/snap/appimage sources and
    constraints (systems, distributions, minimum version, libc, backends). Schema 1 remains valid and
    is read into the schema-2 type.
  - Variant selection that explains every rejection, in a documented rule order, and names every
    missing capability at once.
  - `nexa platform [detect|backends|capabilities]`, `nexa backend list|info|doctor|forget`, and a
    `nexa doctor` that reports interrupted changes. `--json` output is a documented, tested contract.
  - A `Platforms` CI workflow that builds a static musl binary and runs it inside Debian 12, Ubuntu
    24.04, Fedora 40, Arch, openSUSE Tumbleweed, Alpine 3.20, Void and Gentoo stage3, asserting
    detection, discovery, version and capabilities; plus an apt job that parses real `apt-cache` and
    `dpkg-query` output.
  - `docs/cross-distribution/`: audit, architecture, platform support table, backend API, package
    formats and variants, security, testing, installation, execution. RFC 011, decisions
    D-032 … D-042.

- **Package execution and backend routing.** `nexa install`, `nexa upgrade` and `nexa remove` now
  perform a change through the manager that owns the package instead of always going through the
  Nix transaction engine.
  - `nexa-router`: `Router::route` turns a manifest's variants plus the machine's facts into a
    `Route` — backend, identifier, capabilities, privilege, every rejection with a reason.
  - `nexa-exec`: `plan_for` builds a printable `Plan`; `execute` asks the backend before and after
    the change and records only what the machine corroborates; `record_outcome`/`record_failure`
    write the ledger. `Confirmed`, `NotConfirmed`, `Ambiguous` and `Failed` are distinct outcomes
    and only the first is success (D-041).
  - `nexa-state`: migration 5 records `backend` and `source` per item, migration 6 adds the
    `ambiguous` status to both vocabularies. `Ownership::classify` answers who installed a package
    from the ledger and the listing (D-042).
  - `nexa-cli`: `--backend` and `--variant` on `install`, `upgrade` and `remove`; `--take-over` on
    `remove`; `history --show` reports `backend` and `source` per item. A package with only a
    `[build]` recipe still goes to the transaction engine, unchanged.
  - `nexa-repository`: `LocalRegistry::manifest_v2`, sharing one digest-verified reader with
    `manifest`, so a manifest whose only variants are `native`/`flatpak`/`snap` can be read at all.
  - `nexa list` reports packages installed through a manager alongside the profile, each with the
    backend that owns it, and drops one after a confirmed removal.
  - An interrupted native install or removal is reconciled with the backend on the next command:
    `succeeded` / `failed` / `ambiguous` from what the manager actually lists, never a blanket
    `recovered`.
  - `nexa info` names the backend `nexa install` would route the package to, computed by the same
    router, and reads the schema-2 view so a package with no `[build]` can be described at all.
  - Tests: 19 execution tests against scripted backends, a ledger round-trip for `ambiguous`,
    registry tests for the schema-2 reader and for a tampered native manifest, and 15 end-to-end CLI
    tests against a fake `flatpak` that keeps its own installed list — including the manager that
    exits zero and installs nothing.

### Changed

- `rollback` is no longer advertised for dnf and zypper. Both have an undo of their own, but
  `SystemBackend` has no rollback method, so `nexa backend info --json` was promising something no
  code path could perform (D-043).

### Fixed

- A missing *default* configuration file is no longer an error. Only a file named explicitly with
  `--config` must exist, so `nexa platform` works on a machine that has never been configured.
- `nexa platform`'s "no package backend" notice was unreachable because AppImage is always
  available; the notice now asks about system managers specifically.
- A manager's version is reported from whichever tool answered it (Void's `xbps-query`, not
  `xbps-install`), rather than as "no version" for a working manager.
- Architecture detection in the zypper/rpm listing parser is a closed list; a version like
  `128.0-1.1` was being reported as an architecture because it contains a hyphen.
- The selector names every missing capability rather than only the first.
- `nexa info` failed on a schema-2 manifest (`unknown field \`variants\``) because it used the
  schema-1 reader; it now reads the same view `install` does, and `flake`/`attribute` are optional
  in its JSON.
- Integration-test fakes are installed by rename, eliminating an `ETXTBSY` flake.
- `ETXTBSY` from a tool another process was writing at exec time is retried in the apps backend, as
  it already was in the native engine, rather than reported as a broken tool.

## 0.1.0

- Rust 2024 workspace with a pinned toolchain, workspace lints (`unsafe_code` forbidden) and a
  CI gate running `fmt`, `check`, `test` and `clippy` with `-D warnings`.
- `DECISIONS.md`, `ROADMAP.md` and architecture RFCs 001-006.
- `nexa-manifest`: the `package.toml` model, parser, validator with coded diagnostics, a
  curated SPDX list, and `schemas/package.schema.json` kept in step by a drift test.
- `nexa-security`: ed25519 signing, TUF roles (root, timestamp, snapshot, targets), canonical
  JSON, store-path-safe archive inspection, and a trust policy that refuses unfree and
  restricted licences by default.
- `nexa-network`: HTTP fetching with timeouts, retries, conditional requests and size limits.
- `nexa-repository`: repository and channel index formats with validation, the verified remote
  path, a metadata cache, and `LocalRegistry` for offline and test use.
- `nexa-backend`: the `PackageBackend` trait, backend-neutral model, validated `StorePath`,
  and a process runner with timeouts and process-group cleanup.
- `nexa-backend-nix`: the Nix adapter over documented CLIs, tested against a scripted `nix`.
- `nexa-state`: SQLite history with versioned migrations (including the item-outcome
  vocabulary added in migration 2).
- `nexa-resolver`: channel and version selection, dependency ordering, cycle and conflict
  detection, and reproducibility enforcement.
- `nexa-transaction`: build-then-apply engine with dry runs, upgrade replacement, staleness
  detection and history recording for both success and failure.
- `nexa-profiles`: profile layout, status, generation bookkeeping and drift reporting.
- `nexa-cli`: the `nexa` binary with `search`, `info`, `install`, `upgrade`, `remove`, `list`,
  `history`, `rollback`, `verify`, `clean`, `doctor`, `repo`, `deps` and `profile`, a
  `config.toml` with strict unknown-key rejection, stable exit codes, and `--json` on every
  command that reports something.
- Crash recovery: operations a killed process left open are marked `recovered` on the next
  run instead of looking like a permanent crash in `nexa doctor`.
- `nexa-signing`: key sets with one key per TUF role, owner-only key files, chain assembly
  (targets → snapshot → timestamp → root) with per-role expiry policy, rotation plans, and an
  atomic metadata writer. Every produced chain is verified with the client verifier before it is
  returned.
- `nexa-publish-core`: the publication pipeline — validation beyond the format (pinned 40-character
  flake revision, supported backend, channel match), manifest and index writes, `publication.json`,
  re-signing, and a read-back verification. Promotion copies tested bytes between channels without
  rebuilding; an existing version cannot be replaced with different content.
- `nexa-sync`: verified repository synchronisation. First-use trust by pinned root fingerprint (or
  explicit `--trust-on-first-use`), the root → timestamp → snapshot → targets walk, per-file digest
  checks against the signed targets, a staged copy swapped in with two renames, and `--offline`
  reporting of data age. A failed sync leaves the previous verified copy readable.
- `nexa-repository`: `trust` module (root fingerprints, first-use decisions), a caller-supplied
  fetch base, and verified metadata with the exact bytes that were checked.
- `nexa-state`: migration 3 adds repository trust state (accepted root, versions, fetch time,
  pinned fingerprints, first-use flag).
- `nexa-cli`: `nexa sync [--all|--refresh|--offline|--allow-expired]`, `repo add --root-key
  --trust-on-first-use`, `repo list` showing copy age and expiry, and `search`/`info`/`install`
  reading the verified local copy when no `paths.registry` is configured.
- `nexa-system` and `nix/modules/nexa.nix`: `services.nexa` with a declarative surface, and
  `nexa system status|plan|generations|rebuild|rollback` reading real NixOS generations. A rebuild
  requires `services.nexa.allowRebuild = true` plus `--apply`/`--switch`; nothing edits
  `configuration.nix` or the bootloader.
- `services.nexa.systemPackages` resolve to derivations through a per-package descriptor,
  `packages/<id>/nexa-package.nix` (D-029), and are added with `lib.mkAfter` so adding Nexa never
  removes a user package. A missing or invalid descriptor is a `throw` naming the package.
- `nexa publish package` writes the descriptor and binds the publication to a build record (D-027);
  one output per package, path-checked (D-028). `nexa system rollback --generation N --apply`
  targets a named generation through `nix-env --set` plus `nixos-rebuild switch` (D-031).
- Nix CI (`.github/workflows/nix.yml`): every Nix file is parsed, 24 module-evaluation cases run
  against nixpkgs 24.11 (three of them through a full `nixosSystem`), and a VM test boots a machine
  and checks the profile, the declaration file and the absence of a Nexa service.
- Tests: 16 signing-chain, 13 publication-lifecycle (10 end-to-end + 3 unit), 16 synchronisation
  (13 unit + 3 end-to-end), 22 system unit tests, 11 CLI `system` and 5 CLI `sync` end-to-end
  tests, alongside the existing 20 CLI end-to-end tests.
- End-to-end tests in `apps/nexa-cli/tests`: the real binary against a registry on disk and a
  stateful scripted `nix`, including a failed build that must leave the profile untouched.
- `nexa-repository`: `FixtureRepo::new_at`, so a test registry can outlive its constructor.
- Documentation: `README.md`, `docs/architecture/overview.md`,
  `docs/package-format/manifest.md`, `docs/package-format/repository.md`,
  `docs/security/threat-model.md`, `docs/development/workflow.md`.

### Not yet implemented

- `nexa-build`, and the builder tooling around it (`init`/`test`/`inspect`).
- A `pkgs.nexa` derivation: `services.nexa.package` has no default and `diagnostics = true`
  without it is a `throw` (D-030).
- Delegated TUF targets, an HTTPS publish transport, and a merge policy across several
  repositories.
- Repository signing and publishing tooling in `infrastructure/`.
- Nexa Center (Qt/QML).

### Fixed
- The ledger now records the **name the manager uses** for a package (schema 7,
  `operation_items.identifier`), not only the Nexa id. `verify` compared the id against the
  manager's listing and reported a package Nexa had just installed as absent; the same mismatch made
  `nexa remove` refuse to remove it. `install`, `remove`, `list`, `verify` and the ownership verdict
  all compare in the manager's vocabulary now.
- An idle `dpkg` is no longer read as a busy one: `/var/lib/dpkg/lock-frontend` and
  `/var/lib/dpkg/lock` exist permanently on Debian and are `flock`-guarded, so presence was never
  evidence. apt now judges contention from the manager's own stderr, and read-only operations never
  pass through the lock gate at all.
- `nexa update` reports a manager that needs root as `needs-privilege`, rather than as a backend
  missing a capability.
- The aarch64 job mounts a static binary into its containers; a runner-glibc build failed inside
  `debian:12` with `GLIBC_2.39 not found`.
- The aarch64 probe step now captures the container's output and annotates it; it previously failed
  with a bare exit code and no evidence.
- `nexa update` called snap's complete absence of a metadata refresh "needs root"; only a manager
  that has the refresh and lacks the privilege is reported that way now.

## [0.1.3]

Nothing has been released yet. This section records what exists in the tree, so it must only list things that are implemented.

## [Unreleased]

Nothing has been released yet. This section records what exists in the tree, so it must only list things that are implemented.
