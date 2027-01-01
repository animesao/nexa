# RFC-010 — NixOS integration and `nexa system`

Status: accepted and implemented. `nexa-system`, `nix/modules/nexa.nix`,
`nexa system status|plan|generations|rebuild|rollback`, a 24-case module evaluation and a booted
VM test exist and are green in CI (`.github/workflows/nix.yml`). User-facing documentation:
`docs/architecture/nixos-integration.md`. Binding choices: D-024, D-025, D-027, D-028, D-029, D-030, D-031.

## Problem

Nexa manages *user* profiles. NixOS manages *system* generations through
`/etc/nixos/configuration.nix` and `nixos-rebuild`. A user who wants Nexa's package metadata on
their desktop therefore has two package managers and no relationship between them.

The naive fix — having Nexa edit `configuration.nix` and run `nixos-rebuild switch` — is wrong
in every direction that matters: it mutates the user's declarative configuration imperatively,
it runs a system switch without a plan, and it makes Nexa the owner of a file NixOS owns.

## Principle

**Nexa does not generate declarations; it consumes them.**

A NixOS module turns the user's declarative intent into a NixOS option value. Nexa's job is to
*observe* the result honestly, *plan* against it, and *report* it — never to write the
configuration behind the user's back.

## The module (`nix/modules/nexa.nix`)

This is the shape that shipped, not the sketch this RFC started from. The earlier sketch had a
name-keyed repository list with `rootKeyId`/`channel` per entry, `confirm` flags and a `--flake`
evaluation path; each was dropped for a reason recorded below.

```nix
services.nexa = {
  enable = true;

  # repositories the machine may use, as id = base URL. Registered is not trusted: the root key
  # is still pinned out-of-band with `nexa repo add --root-key`.
  repositories.official = "https://packages.nexa.example/";
  enabledRepositories = [ "official" ];

  # package ids, resolved to derivations through the descriptors the publisher wrote
  systemPackages = [ "firefox" "git" "neovim" ];

  # optional extra binary cache; its signing key is deliberately NOT added
  cache = "https://cache.nexa.example/";
  useCache = true;

  allowRebuild = false;   # `nexa system rebuild` refuses entirely while false
  systems = [ "x86_64-linux" ];
  diagnostics = false;    # install the CLI; requires `package`
};
```

What the module does:

- writes **one generated file**, `/etc/nexa/system.toml`, containing the declaration the Rust side
  reads (`Declaration` in `nexa-system`). It is a plain file, not a store symlink, because an
  offline machine must still be able to read it without a Nix evaluation;
- resolves every `systemPackages` id through `<repositoryRoot>/packages/<id>/nexa-package.nix` and
  contributes the resulting **derivations** to `environment.systemPackages` with `lib.mkAfter`, so
  adding Nexa can never remove a package the user already listed;
- optionally adds a substituter to `nix.settings.substituters`, also with `mkAfter`.

What it deliberately does not do: it adds no `trusted-public-keys` entry for `cache` (a key that
arrives with the thing it authenticates authenticates nothing), starts no service or timer, runs
nothing as root, and never writes to `configuration.nix`.

### Descriptors

A descriptor is one Nix file per package id. Three forms are accepted, and the module decides
which by reading the function's arity with `builtins.functionArgs` rather than guessing:

| Form | Meaning |
| --- | --- |
| `{ }: { package = …; meta = { id; version; }; }` | what `nexa publish package` writes |
| `{ pkgs }: { package = …; }` | hand-written, no flake needed |
| `{ package = …; }` | a plain attribute set |

A missing file, a descriptor with no `package` attribute, or a descriptor that does not evaluate
is a `throw` that names the package id. A silently missing program is far worse than a failed
evaluation. `meta.id` is not trusted for resolution: the directory name is the id.

### Assertions

Evaluation fails for: an enabled repository that is not declared; a repository URL that is
neither `https://` nor `file://`; a `cache` that is not `https://`; a `systemPackages` entry that
is not a package id (`[a-z0-9][a-z0-9-]*`, which also rules out `../` path traversal); and a
`systems` list that does not include `pkgs.system`. `allowRebuild = true` without
`diagnostics = true` is a warning, not an error: the declaration is still correct, there is just
nobody to act on it.

## `nexa system` commands

| Command | Reads | Writes | Requires |
| --- | --- | --- | --- |
| `status` | generations, declaration | nothing | – |
| `generations` | `/nix/var/nix/profiles/system-*-link` | nothing | NixOS |
| `plan` | declaration, verified copy, generations | nothing | a declaration |
| `rebuild` | as `plan` | a history entry, and the system | `allowRebuild = true`, `--apply` |
| `rollback` | as `generations` | a history entry, and the system | `allowRebuild = true`, `--apply` |

`plan` is pure (`nexa_system::Plan::build`), so reviewing it cannot change the machine. `rebuild`
without `--apply` *is* `plan`. With `--apply` it runs `nixos-rebuild switch test`; `--switch` also
makes it the boot default. Both refuse outright when `/run/current-system/sw/bin/nixos-rebuild` is
absent, because a reconfiguration that silently does nothing is worse than a refusal.

`rollback` takes an optional generation number. With `--apply` it points the `system` profile at
that generation with `nix-env --profile /nix/var/nix/profiles/system --set <link>` and then runs
`nixos-rebuild switch` — because `nixos-rebuild --rollback` only steps back a single generation and
cannot honour a named target (D-031).

## What changed from the original sketch, and why

- **No `rootKeyId`/`channel` per repository.** Trust is pinned by the CLI (`nexa repo add
  --root-key`) and lives in Nexa's state, not in `configuration.nix`. Duplicating it in the
  declaration would give two answers to "which key is trusted", which is exactly the disagreement
  D-024 exists to prevent.
- **No `confirm` flags.** A plan is the default and `--apply` is the consent. A second boolean that
  essentially means the same thing is a chance for the two to disagree.
- **No `nix flake check`, no `--flake` evaluation path.** There is no `flake.nix` in this tree
  (D-024), and `plan` does not shell out to `nixos-rebuild dry-build`: it compares the declaration
  against the verified repository copy, which is what Nexa actually knows.
- **No systemd path check ("diagnostics interval").** A daily timer running as root to tell you
  what changed is a privileged service the design does not need. `diagnostics` only installs the
  CLI.
- **`packages = [ "firefox" ]` became `systemPackages`**, matching the declaration field and the
  Rust type, so the same vocabulary is used on both sides of the boundary.

## Testing

Three CI jobs, all against nixpkgs 24.11, all real:

- `nix syntax` — every Nix file in the tree parses.
- `nixos module evaluation` — 24 cases: 21 through `lib.evalModules` with stubbed NixOS options
  (fast, no module list) and 3 through a full `nixpkgs.lib.nixosSystem`, so the assertions are the
  ones a user would really hit. Each case reports `{ name, passed, detail }` as JSON, and a
  separate step re-evaluates only the failures without `tryEval` so the trace survives.
- `nixos VM test` — boots a machine and checks the declared package is in
  `/run/current-system/sw/bin`, that `/etc/nexa/system.toml` has the expected keys and values, and
  that no Nexa service runs.

Two testing traps this RFC keeps as documentation of the failure: descriptors are resolved with
`builtins.pathExists`, so a test must pass a **source path**, never an unrealised derivation's
output (it does not exist at evaluation time); and a real NixOS system already contains packages of
its own, so "the module added exactly one package" is the wrong assertion — membership is.

## Honest limits

- `pkgs.nexa` is not in nixpkgs, so `services.nexa.package` defaults to `null` and `diagnostics =
  true` without it is a `throw` (D-030). The derivation exists at `nix/packages/nexa.nix` and
  can be passed with `pkgs.callPackage`. The VM test asserts the CLI is absent because the
  module does not install a package unless `package` is set.
- A non-flake vs flake distinction does not arise: Nexa never evaluates a flake in the system path.
- `systemPackages` are resolved at *evaluation* time from `<repositoryRoot>`, a local mirror. There
  is no HTTPS fetch of descriptors during evaluation, and no per-package version pinning: the
  descriptor is regenerated from the highest published version across channels (D-029).
