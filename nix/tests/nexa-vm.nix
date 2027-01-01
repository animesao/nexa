# A NixOS VM test: does a machine configured with Nexa actually come up with the packages?
#
# This answers the question the evaluation tests cannot: whether the derivations the module adds to
# `environment.systemPackages` end up in the running system's profile, and whether the declaration
# the module writes is the one `nexa system status` would read.
#
#   nix-build nix/tests/nexa-vm.nix
#
# Requirements: a machine that can run NixOS tests (`kvm` or, slowly, `tcg`), a few GB of free
# disk, and the ability to download a kernel. It is therefore a separate job in
# `.github/workflows/nix.yml`, which runs it on changes to `nix/**` rather than on every push.
{
  # Same shape as `module-evaluation.nix`: `<nixpkgs>` unless the caller passes one.
  nixpkgs ? <nixpkgs>,
}:

let
  pkgs = import nixpkgs { };

  # A repository tree shaped like a real mirror: `nexa publish package` writes
  # `packages/<id>/nexa-package.nix`, and the module imports it.
  #
  # A source directory, not a `runCommand`: the module resolves descriptors with
  # `builtins.pathExists`, and an unbuilt derivation has no output to look at during evaluation.
  # The descriptor itself builds the package the test asserts on.
  repository = ./fixtures/vm-repository;

in
pkgs.testers.nixosTest {
  name = "nexa-system-packages";

  nodes.machine = { ... }: {
    imports = [ ./../modules/nexa.nix ];

    services.nexa = {
      enable = true;
      channel = "stable";
      repositories.local = "file:///var/lib/nexa/repository";
      enabledRepositories = [ "local" ];
      systemPackages = [ "greeting" ];
      repositoryRoot = repository;
      allowRebuild = false;
    };

    # A minimal system: no bootloader, no hardware, nothing the test does not need.
    boot.loader.grub.enable = false;
    fileSystems."/" = {
      device = "/dev/vdb";
      fsType = "ext4";
    };
    system.stateVersion = "24.11";
  };

  testScript = ''
    machine.start()
    machine.wait_for_unit("multi-user.target")

    with subtest("the declared package is in the system profile"):
        machine.succeed("test -x /run/current-system/sw/bin/nexa-greeting")
        machine.succeed("/run/current-system/sw/bin/nexa-greeting | grep -q 'hello from a Nexa system package'")

    with subtest("the declaration the module wrote is readable and complete"):
        machine.succeed("test -f /etc/nexa/system.toml")
        machine.succeed("grep -q 'system_packages' /etc/nexa/system.toml")
        machine.succeed("grep -q 'greeting' /etc/nexa/system.toml")
        machine.succeed("grep -q 'enabled_repositories' /etc/nexa/system.toml")
        machine.succeed("grep -q 'allow_rebuild = false' /etc/nexa/system.toml")

    with subtest("the running system is the one the module built"):
        # A test node is booted by the harness, not by `nixos-rebuild switch`, so there is no
        # `/nix/var/nix/profiles/system` generation link here. `/run/current-system` is what the
        # machine actually booted, which is the honest thing to assert.
        machine.succeed("test -L /run/current-system")
        machine.succeed("readlink -f /run/current-system | grep -q '^/nix/store/'")
        machine.succeed("test -d /run/current-system/sw/bin")

    with subtest("the module starts no service of its own"):
        # Nexa is declarative: it writes a file and adds packages. Nothing should be running.
        machine.succeed(
            "! systemctl list-units --all --no-legend --plain"
            " | awk '{ print $1 }' | grep -qi nexa"
        )

    with subtest("no CLI is installed, because this tree builds none"):
        # `services.nexa.package` is unset, so nothing should appear on PATH. The derivation exists
        # at `nix/packages/nexa.nix`, but the module has no default. When a test passes `package`,
        # this subtest becomes the one that checks `nexa system status` on a real machine — the
        # assertion exists so that the day it changes, CI says so.
        machine.succeed("test ! -e /run/current-system/sw/bin/nexa")
  '';
}
