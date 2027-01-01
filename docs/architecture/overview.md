# Architecture overview

Nexa is a workspace of small crates. Each one has a single responsibility, a `README.md`
stating what it does *and does not* do, and tests for its own behaviour. Dependencies point
downward only: the CLI knows about everything, a backend knows about nothing above itself.

```
                       ┌──────────────┐
                       │  nexa-cli    │
                       └──────┬───────┘
             ┌────────────────┼─────────────────┐
             │                │                 │
      ┌──────▼──────┐  ┌──────▼──────┐  ┌───────▼───────┐
      │nexa-profiles│  │nexa-        │  │nexa-repository│
      │             │  │ transaction │  │ + nexa-network│
      └──────┬──────┘  └──────┬──────┘  └───────┬───────┘
             │                │                 │
             │         ┌──────▼──────┐   ┌──────▼──────┐
             │         │nexa-resolver│   │nexa-manifest│
             │         └──────┬──────┘   └──────┬──────┘
             │                │                 │
             │         ┌──────▼──────┐   ┌──────▼──────┐
             └────────►│ nexa-backend│   │nexa-security│
                       └──────┬──────┘   └─────────────┘
                       ┌──────▼───────┐   ┌─────────────┐
                       │nexa-backend- │   │ nexa-state  │
                       │     nix      │   └─────────────┘
                       └──────────────┘
```

## Crate responsibilities

| Crate | Owns | Does not own |
| --- | --- | --- |
| `nexa-manifest` | `package.toml` model, parsing, validation, schema version. | Reading repositories, resolving versions. |
| `nexa-security` | ed25519 signing, TUF roles, archive inspection, trust policy. | Fetching, storage, deciding what to install. |
| `nexa-network` | HTTP client: retries, timeouts, caching headers, size limits. | Authentication, parsing. |
| `nexa-repository` | Repository and channel index formats, verification, `LocalRegistry`, cached fetch. | Choosing a version for a user. |
| `nexa-platform` | Detecting the distribution, architecture, libc, init, privileges and installed managers; no assumptions, no writes, no root. | Running a package manager, deciding what to do. |
| `nexa-backend` | The `PackageBackend` and `SystemBackend` traits, backend-neutral model, capabilities, process runner, store-path validation. | Any Nix-specific or manager-specific detail. |
| `nexa-backend-native` | apt, dnf, pacman, zypper, apk, xbps, portage: argv, listing parsers, lock detection, privilege checks, the recovery journal. | Choosing between backends, reading manifests. |
| `nexa-backend-apps` | Flatpak, Snap and AppImage as optional integrations. | Installing those tools; configuring a remote. |
| `nexa-backend-nix` | The Nix adapter: argument vectors, output parsing, version pin. | Anything it can avoid knowing about Nix. |
| `nexa-router` | Choosing the variant, backend and identifier for a package on this machine, with a typed reason for every rejected variant. | Running anything, reimplementing selection. |
| `nexa-resolver` | Channel/version selection, dependency ordering, conflict checks, reproducibility. | Building, installing. |
| `nexa-exec` | Executing a routed change through a package-name backend and recording only what the backend confirmed (before/after comparison). | The Nix path (`nexa-transaction` owns it). |
| `nexa-source` | The source contract: searchable catalogues, candidate vocabulary, compatibility verdicts, trust levels, ranking with every refusal typed. | Installing, fetching, writing anything. |
| `nexa-source-nix`, `nexa-source-aur`, `nexa-source-github`, `nexa-source-catalogue` | Adapters for Nixpkgs, the AUR, GitHub Releases and a Nexa catalogue, on top of `nexa-source`. | Choosing what to install. |
| `nexa-transaction` | Ordering, build-before-apply, profile mutation, history recording. | Deciding *what* to install. |
| `nexa-profiles` | Profile paths, status, generation bookkeeping, drift reporting. | Mutating profiles. |
| `nexa-state` | SQLite schema, migrations, operation history, repository records. | Being a source of truth about installed software. |
| `nexa-signing` | Producing signed metadata: keys, chain assembly, rotation plans, atomic writes. | Verifying anything; storing repositories. |
| `nexa-publish-core` | The publication pipeline: validation, index and manifest writes, promotion, `publication.json`. | Running `nix build`; signing primitives. |
| `nexa-sync` | Verified synchronisation: first-use trust, update walk, staging swap, offline reads. | Deciding policy, signing, owning the schema. |
| `nexa-system` | NixOS generations, the declarative `system.toml` model, and the plan for a rebuild. | Executing a rebuild; writing configuration. |
| `nexa-cli` (`apps/nexa-cli`) | Argument parsing, configuration, output formatting, exit codes, command wiring. | Any decision a crate can make: it calls one library entry point per command. |

Cross-distribution support adds a layer *below* the backend boundary rather than inside it:
`nexa-platform` answers "what machine is this" (with no assumptions), and two backend families sit
behind two different traits — `PackageBackend` for artifacts (Nix) and `SystemBackend` for a
distribution's own manager. `docs/cross-distribution/architecture.md` covers that in full.

## The three layers that matter

1. **Metadata layer.** `nexa-manifest` + `nexa-security` + `nexa-repository`. Pure data in,
   verified data out. Nothing here executes anything.
2. **Decision layer.** `nexa-resolver`. Input: verified manifests plus what is installed.
   Output: a `Plan` - an explicit, ordered, human-readable list of changes.
3. **Effect layer.** `nexa-transaction` + `nexa-backend*` + `nexa-profiles`. Applies the plan
   with the build-before-apply guarantee and records the outcome in `nexa-state`.

The boundary between decision and effect is the `Plan` value, which is serialisable. That is
deliberate: a plan can be shown to the user, stored in history, and replayed for auditing.

## Data flow of `nexa install firefox`

1. Load configuration and the trust policy (`nexa-cli::config`).
2. Open the state store and mark any operation a crash left `running` as `recovered`, so
   history never shows a permanent half-finished install.
3. Read the package source: the local registry (`paths.registry`) or the verified copy
   `nexa sync` wrote from a remote repository.
4. Ask the registry for the best `firefox` for this channel and system.
5. `Router::route` decides how this package reaches the machine: Nix, or a variant served by
   a native backend, with every rejection listed. A package with only a `[build]` recipe
   keeps going to the Nix path below; a routed package goes through `nexa-exec` instead.
6. `Resolver::plan` walks runtime dependencies depth first, rejecting cycles, conflicts and
   non-reproducible manifests, and produces a `Plan`.
7. Print the plan; on `--dry-run`, record the operation and stop here: nothing is built.
8. `Engine::apply` realises every package, then calls the backend once to add the paths and
   once to remove superseded ones. On the native path, `nexa-exec` asks the manager what it
   has before and after, and records success only when the change is confirmed.
9. History is written with the plan JSON and per-item outcomes.

## Invariants

- The backend is always right about what is installed; `nexa-state` is a cache.
- Nothing is applied to a profile before everything it needs is built.
- A failing operation leaves the active generation untouched and is still recorded.
- Every path handed to a backend is a validated `StorePath`; every argument is a `Vec` element,
  never a shell string.
- Nix is reachable only through `nexa-backend-nix`, and only through documented CLIs.

## Extending

- **A new backend**: implement `PackageBackend`, add it to the CLI's backend selection, and
  add conformance tests using `nexa-backend`'s `testing::NullBackend` as the behaviour
  reference.
- **A new manifest field**: `crates/nexa-manifest/src/manifest.rs`, a validation rule in
  `validate.rs`, the JSON Schema, `docs/package-format/manifest.md`, and the consistency test.
- **A new command**: only when the library support exists and is tested. No stub commands.
  Add it to `apps/nexa-cli/src/cli.rs`, dispatch it in `lib.rs`, implement it in
  `src/commands/`, and cover it in `apps/nexa-cli/tests/cli.rs`.
