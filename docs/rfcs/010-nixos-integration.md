# RFC-010 — NixOS integration and `nexa system`

Status: accepted and implemented in part. `nexa-system`, `nix/modules/nexa.nix` and
`nexa system status|plan|generations|rebuild|rollback` exist and are tested against a NixOS-shaped
profile directory; a NixOS VM test is still missing, and `systemPackages` are not wired into
`environment.systemPackages` (see D-025). User-facing documentation:
`docs/architecture/nixos-integration.md`.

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

```nix
services.nexa = {
  enable = true;

  # repositories whose signed metadata Nexa may use; pinned by root key id
  repositories = [{
    id = "official";
    url = "https://packages.nexa.example/";
    rootKeyId = "b7c3…";        # required: trust is configured, never assumed
    channel = "stable";
  }];

  # packages Nexa's metadata resolves into the system profile
  packages = [ "firefox" "git" "neovim" ];

  cache = {
    enable = true;             # point Nix's substituters at Nexa's binary cache
    url = "https://cache.nexa.example/";
  };

  diagnostics = {
    enable = true;             # expose `nexa system status` facts as a systemd path check
    interval = "daily";
  };
};
```

Options are `mkOption` with explicit types, a `mkEnableOption`, and assertions that fail
evaluation for contradictory settings (e.g. a repository without `rootKeyId`). The module:

- installs the Nexa CLI from the flake's package output;
- writes a **single generated file** `services.nexa.configFile`
  (`/etc/nexa/config.toml`) containing repository and channel configuration — this is Nexa's own
  file, not NixOS's;
- contributes the resolved store paths to `environment.systemPackages` **via Nix evaluation of
  the flake**, so the packages are part of the system generation like any other, and rollback
  works because NixOS rollback works;
- optionally sets `nix.settings.substituters`/`trusted-public-keys` for the cache;
- never writes to `configuration.nix`, never touches the bootloader, never partitions anything.

Because packages enter `environment.systemPackages`, the *declaration* is Nix's and the
*metadata* is Nexa's: `nixos-rebuild test` is the plan, `switch` is the apply, and the
generation list is the rollback mechanism. Nexa does not duplicate any of it.

## `nexa system` commands

| Command | Guarantee |
| --- | --- |
| `status` | Read-only. Current generation number, build date, kernel, enabled Nexa repositories, metadata freshness. Fails if the module is not enabled. |
| `plan` | Runs `nixos-rebuild dry-build` in a scratch `--flake` evaluation and prints what would change. **Never** builds or activates. |
| `generations` | Real NixOS generations from the generation directory (`/nix/var/nix/profiles/system-*-link`), not from SQLite. |
| `rebuild` | Requires `--confirm`. Runs `nixos-rebuild switch` with the generated Nexa config. Records the operation in history. |
| `rollback` | Requires `--confirm`. Switches the system profile to an earlier real generation. |

Every mutating command refuses unless it can show the exact files it will touch first. `plan` is
the default for `rebuild` when `--confirm` is absent: the command degrades to a plan and says so,
rather than failing silently.

## Honest limits

- System operations require root. Nexa will run them only when already root — it never escalates
  with `sudo`, because a package manager that can prompt for a password is a social-engineering
  target.
- Flake and non-flake configurations are *not* both supported at first. `plan`/`rebuild`
  evaluate via `nixos-rebuild build --flake`; a non-flake `configuration.nix` is detected and
  reported as unsupported, rather than half-working.
- Testing requires a NixOS VM. The module is validated with `nix eval` and `nix flake check` in
  CI; the VM test (`tests/nixos-vm/`) covers generation creation and rollback and is marked as
  skipped-not-passed when Nix is unavailable. A static check is never reported as a VM test.
