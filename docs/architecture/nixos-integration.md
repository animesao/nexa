# NixOS integration

Nexa does not own the system. NixOS does, through `configuration.nix` and `nixos-rebuild`.
Everything in `nexa-system` and `nix/modules/nexa.nix` exists to make the *safe* path the easy
one, and to make the unsafe ones impossible to take by accident.

## The module

`services.nexa` has a small, explicit surface:

| Option | Type | Default | Meaning |
| --- | --- | --- | --- |
| `enable` | bool | `false` | Declare Nexa intent on this machine |
| `channel` | `stable` \| `testing` \| `edge` | `stable` | Channel system packages resolve from |
| `repositories` | attrs of URL | `{}` | Repositories this machine may use |
| `enabledRepositories` | list of id | `[]` | Which of those are enabled |
| `systemPackages` | list of id | `[]` | Packages Nexa manages system-wide |
| `cache` | URL or null | `null` | Additional binary cache |
| `useCache` | bool | `true` | Allow substitution (never disables checking) |
| `allowRebuild` | bool | `false` | Whether `nexa system rebuild` may run at all |
| `systems` | list of system | `[]` | Restrict the declaration to these systems |
| `repositoryRoot` | path | `/var/lib/nexa/repository` | Local mirror descriptors are read from |
| `package` | package or null | `null` | The Nexa CLI to install |
| `diagnostics` | bool | `false` | Install the `nexa` CLI for users (requires `package`) |

The module writes **one file**, `/etc/nexa/system.toml`, containing the declaration. It does not
write a systemd unit, does not run anything as root, and does not edit any configuration file —
being a NixOS module, it *is* part of the configuration the user writes.

`systemPackages` are the one place where declaring is not enough. NixOS accepts a *derivation* in
`environment.systemPackages`, never a name, so the module resolves each id through the descriptor a
publisher writes beside the manifest — `<repositoryRoot>/packages/<id>/nexa-package.nix` — and adds
the result with `lib.mkAfter`, so adding Nexa can never remove a package the user already listed. A
descriptor may be `{ }: { package = …; meta = …; }`, a function that wants `pkgs` (the module reads
its arity with `builtins.functionArgs` rather than guessing), or a plain attribute set. A missing
file, or one with no `package` attribute, is a `throw` that names the package id: a silently missing
program would be far worse than a failed evaluation.

Assertions reject the obvious mistakes at evaluation time: an enabled repository that is not
declared, a non-`https`/`file` URL, a plaintext cache, or a `systems` list that excludes this
machine. A binary cache is added with `mkAfter`, so it can never remove a substituter configured
elsewhere. Its signing key is deliberately **not** added by the module: a key that arrives with
the thing it authenticates authenticates nothing.

## `nexa system` commands

| Command | Reads | Writes | Requires |
| --- | --- | --- | --- |
| `status` | generations, declaration | nothing | – |
| `generations` | `/nix/var/nix/profiles/system-*-link` | nothing | NixOS |
| `plan` | declaration, verified copy, generations | nothing | a declaration |
| `rebuild` | as `plan` | a history entry, and the system | `allowRebuild = true`, `--apply`/`--switch` |
| `rollback` | as `generations` | a history entry, and the system | `--apply` |

`plan` is computed from data only (`nexa_system::Plan::build`), so reviewing it cannot change the
machine. It lists the syncs, installs and keeps, reports the blocking reason when a declared
package is in no enabled repository, and states whether the declaration permits a rebuild at all.

`rebuild` without `--apply` prints the plan and stops. With `--apply` it runs
`nixos-rebuild switch test` (this boot only); with `--switch` it runs `nixos-rebuild switch` (also
the boot default). It refuses outright when `/run/current-system/sw/bin/nixos-rebuild` is absent,
because a reconfiguration that silently does nothing is worse than a refusal.

## Why Nexa does not generate the configuration

A package manager that can write `configuration.nix` can change anything in it: services, users,
firewall, bootloader. Nexa therefore never generates the NixOS configuration it applies. The plan
it prints is a cross-check for the user — *this is what Nexa expects to be different* — and the
NixOS evaluation remains the single author of the system.

## Rollback is NixOS's rollback

Generations come from `/nix/var/nix/profiles/system-<n>-link`, and the active one is whatever the
`system` symlink resolves to — not the highest number, which would be wrong after a rollback.
`nexa system rollback` reports the target generation and refuses to switch without `--apply`. With
`--apply` it points the `system` profile at that generation with
`nix-env --profile /nix/var/nix/profiles/system --set <link>` and then runs `nixos-rebuild switch`,
because `nixos-rebuild --rollback` only ever steps back a single generation and cannot honour a
named target. There is no Nexa-side table of "last good system": any such table could disagree with
the bootloader, and the bootloader wins.

## Tested versions

The Rust-side logic is tested against a directory layout that mirrors
`/nix/var/nix/profiles` (see `apps/nexa-cli/tests/system.rs`).

The module is tested against **nixpkgs 24.11** in CI, by `.github/workflows/nix.yml`, in three
jobs:

- `nix syntax` — every Nix file in the tree parses.
- `nixos module evaluation` — 24 cases, 21 of them through `lib.evalModules` (fast, no nixpkgs
  module list) and 3 through a *real* `nixpkgs.lib.nixosSystem` with the full NixOS module list, so
  the assertions are the ones a user would actually hit. The job writes a JSON verdict per case and
  fails with the names, which is what makes a red run diagnosable without a rebuild.
- `nixos VM test` — boots a machine with `nix/tests/nexa-vm.nix`, checks the declared package is in
  `/run/current-system/sw/bin`, that `/etc/nexa/system.toml` is complete, and that no Nexa service
  runs.

There is no `flake.nix` (D-024), so nothing pins nixpkgs by lock file; each job sets `nix_path` to
`nixos-24.11` and says so, rather than implying a pin it does not have. `lib.generators.toTOML` does
not exist in 24.11, which is why the module carries a small hand-written TOML writer for its
fixed set of scalar fields.

## What is not implemented

- `nexa system rebuild` does not build a *Nexa-generated* configuration; it reconfigures NixOS
  from `configuration.nix`. Nexa-managed `systemPackages` are validated and planned in Rust; on the
  NixOS side they reach `environment.systemPackages` because the module resolves their descriptors,
  not because `nexa system rebuild` rewrites anything.
- `pkgs.nexa` is not in nixpkgs, so `services.nexa.package` has no default and `diagnostics =
  true` without it is a `throw` (D-030). The derivation lives at `nix/packages/nexa.nix`; call it
  as `pkgs.callPackage /path/to/nexa/nix/packages/nexa.nix { }`. The VM test asserts the CLI is
  absent because the module does not install a package unless `package` is set.
- Removing a package Nexa did not install: the plan reports the difference but never plans a
  removal of something it cannot prove it added.
