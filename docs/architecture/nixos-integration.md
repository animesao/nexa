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
| `diagnostics` | bool | `false` | Install the `nexa` CLI for users |

The module writes **one file**, `/etc/nexa/system.toml`, containing the declaration. It does not
write a systemd unit, does not run anything as root, and does not edit any configuration file —
being a NixOS module, it *is* part of the configuration the user writes.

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
`nexa system rollback` reports the target generation and refuses to switch without `--apply`;
with `--apply` it delegates to `nixos-rebuild --rollback switch`. There is no Nexa-side table of
"last good system": any such table could disagree with the bootloader, and the bootloader wins.

## Tested versions

The Rust-side logic is tested against a directory layout that mirrors
`/nix/var/nix/profiles` (see `apps/nexa-cli/tests/system.rs`). The module itself is written against
the NixOS module conventions of NixOS 24.05 and later (`lib.generators.toTOML`,
`lib.mkEnableOption`, `nix.settings`) but is **not** evaluated in CI: no NixOS evaluation runs in
this repository's gate. That is a real limitation and is stated in `ROADMAP.md` rather than
implied away.

## What is not implemented

- `nexa system rebuild` does not build a *Nexa-generated* configuration; it reconfigures NixOS
  from `configuration.nix`. Nexa-managed `systemPackages` are validated and planned, but wiring
  them into `environment.systemPackages` automatically would mean generating configuration, which
  is the thing this design refuses to do.
- Removing a package Nexa did not install: the plan reports the difference but never plans a
  removal of something it cannot prove it added.
