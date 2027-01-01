# The documented way to use Nexa on a NixOS machine.
#
# Nexa does not generate this file and nothing writes to it: you write your configuration, Nix
# evaluates it, and `services.nexa` is one module among the rest. Copy the block you need, not the
# whole file.
{ config, pkgs, ... }:

{
  imports = [
    # From a local checkout of Nexa, or from wherever your flake puts it.
    /etc/nixos/nexa/modules/nexa.nix
  ];

  services.nexa = {
    enable = true;
    channel = "stable";

    # Repositories the machine may use, and the ones it actually enables. Registering is not
    # trusting: `nexa sync` still refuses a repository whose root key has not been pinned, which is
    # why the first sync on a new machine is a deliberate step.
    repositories.official = "https://packages.example.org/";
    enabledRepositories = [ "official" ];

    # Packages Nexa manages system-wide. Each id becomes a derivation through
    # `<repositoryRoot>/packages/<id>/nexa-package.nix`, which `nexa publish` writes and signs, and
    # the derivation is added to `environment.systemPackages` like any other. The directory must be
    # a checkout of the published repository that the Nix daemon can read.
    repositoryRoot = "/var/lib/nexa/repository";
    systemPackages = [ "firefox" "hello" ];

    # An extra binary cache. Its *key* is deliberately not added by the module: a key that arrives
    # with the cache it authenticates authenticates nothing.
    cache = "https://cache.example.org/";

    # A reconfiguration is a deliberate act. Leave this false: `nexa system rebuild` refuses to run
    # even when `--apply` is given.
    allowRebuild = false;

    # Install the CLI for users. `nexa` is not in nixpkgs yet; pass the derivation from this tree
    # with `pkgs.callPackage /path/to/nexa/nix/packages/nexa.nix { }`.
    diagnostics = false;
    # package = pkgs.callPackage /path/to/nexa/nix/packages/nexa.nix { };
  };

  # Nexa adds one file, `/etc/nexa/system.toml`, and (with `diagnostics`) one package. It adds no
  # systemd unit, no timer and nothing that runs as root. Everything else stays yours.
}
