# Nexa Package System

Nexa is an independent package manager for Linux distributions. It has two backend families: a Nix
backend that reuses the Nix store, NAR archives and binary caches, and a set of native backends that
drive the package manager your distribution already ships (apt, dnf, pacman, zypper, apk, xbps,
portage), plus optional Flatpak, Snap and AppImage integration.

Nexa does not replace your distribution's package manager, and it does not need Nix. On a Debian
machine it can use apt; on a NixOS machine it uses Nix; the core is distribution-independent and
each backend is an adapter behind one trait.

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
   (data)          (signed, HTTPS)      (versions,       (review-   (build first,      (generation,
                                          conflicts)       able)      apply once)        rollback)
```

## Status

Nexa is pre-1.0 and incomplete. This table is the honest state of the tree, not a wish list:

| Component | State |
| --- | --- |
| `nexa-manifest` - `package.toml` model, validation, JSON Schema | implemented, tested |
| `nexa-security` - ed25519 signatures, TUF metadata, archive safety | implemented, tested |
| `nexa-repository` - signed indexes, local registry, cached fetching | implemented, tested |
| `nexa-backend` - backend trait, process runner, store-path validation | implemented, tested |
| `nexa-backend-nix` - Nix adapter over documented CLIs | implemented, tested against a scripted `nix` |
| `nexa-platform` - os-release/arch/libc/init/privilege detection, manager discovery | implemented, tested against fake machines and eight real containers |
| `nexa-backend` - the `SystemBackend` contract, capabilities, errors | implemented, tested |
| `nexa-backend-native` - apt, dnf, pacman, zypper, apk, xbps, portage adapters | implemented; apt `supported`, the rest `partial` (see the support table) |
| `nexa-backend-apps` - Flatpak, Snap, AppImage | implemented; Flatpak/AppImage `partial`, Snap `experimental` |
| `nexa platform`, `nexa backend list\|info\|doctor\|forget` | implemented, tested end to end; asserted inside eight distribution containers in CI |
| Schema-2 `[[variants]]` and variant selection with explanations | implemented and tested; **no command calls the selector yet** |
| `nexa-state` - SQLite history, migrations | implemented, tested |
| `nexa-resolver` - versions, dependency order, conflicts, reproducibility | implemented, tested |
| `nexa-profiles` - profile layout, status, drift reporting | implemented, tested |
| `nexa-transaction` - build-then-apply engine, dry runs, history | implemented, tested |
| `nexa-signing` - keys, signed chains, rotation plans, atomic metadata writes | implemented, tested |
| `nexa-publish-core` - publication pipeline, promotion | implemented, tested |
| `nexa-sync` - verified repository synchronisation, first-use trust | implemented, tested |
| `nexa-system` - NixOS generations, declaration, rebuild plan | implemented, tested |
| `nexa-cli` - the `nexa` command | implemented, tested end to end through the real binary |
| `nexa sync`, `nexa repo add` - remote repositories with pinned roots | implemented, tested end to end over `file://` |
| `nexa system status/plan/generations/rebuild/rollback` | implemented, tested against a fake NixOS profile layout |
| NixOS module (`nix/modules/nexa.nix`) | implemented; 24 evaluation cases and a booted VM test, green in CI |
| `nexa-build`, builder tooling (`init`/`test`/`inspect`) | **not implemented yet** |
| Release packaging, `pkgs.nexa` derivation | **not implemented yet** |
| Nexa Center (Qt/QML GUI) | **not started**, by design (needs a stable API first) |

Cross-distribution support has its own documents: `docs/cross-distribution/` — architecture, the
platform support table (with the evidence behind each status), the backend API, package formats and
variants, security, testing, and installation. The audit that preceded the work is
`docs/cross-distribution/audit.md`.

Nothing in this repository is published, and no command that is advertised in the roadmap
exists in a stub form: a command appears when it works. See `ROADMAP.md` for the phase plan
and `DECISIONS.md` for the choices already made.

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
- `docs/rfcs/` - the architecture decisions of record
- `ROADMAP.md`, `DECISIONS.md`, `CHANGELOG.md`

## Licence

Apache-2.0 OR MIT.
