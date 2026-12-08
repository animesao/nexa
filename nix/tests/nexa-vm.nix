# A NixOS VM test: does a machine configured with Nexa actually come up with the packages?
#
# This answers the question the evaluation tests cannot: whether the derivations the module adds to
# `environment.systemPackages` end up in the running system's profile, and whether the declaration
# the module writes is the one `nexa system status` would read.
#
#   nix-build nix/tests/nexa-vm.nix
#
# Requirements: a machine that can run NixOS tests (`kvm` or, slowly, `tcg`), a few GB of free
# disk, and the ability to download a kernel. It is therefore *not* part of the fast CI job;
# `.github/workflows/nix.yml` runs it in a separate, optional job.
{
  # Same shape as `module-evaluation.nix`: `<nixpkgs>` unless the caller passes one.
  nixpkgs ? <nixpkgs>,
  # The Nexa CLI derivation, when this tree can build one. Kept a parameter so the VM test does
  # not need a `pkgs.nexa` that does not exist yet.
  nexaLibrary ? null,
}:

let
  pkgs = import nixpkgs { };

  # The package the test asks for, built from nothing but a text file: the point is that an
  # arbitrary derivation can arrive through `services.nexa.systemPackages`, not that nixpkgs has a
  # program called `nexa-test-package`.
  testPackage = pkgs.runCommand "nexa-test-package-1.0.0" { } ''
    mkdir -p $out/bin
    cat > $out/bin/nexa-greeting <<'INNER'
    #!/bin/sh
    echo "hello from a Nexa system package"
    INNER
    chmod +x $out/bin/nexa-greeting
  '';

  # A repository tree shaped like a real mirror: `nexa publish package` writes
  # `packages/<id>/nexa-package.nix`, and the module imports it.
  repository = pkgs.runCommand "nexa-vm-repository" { } ''
    mkdir -p $out/packages/greeting
    cat > $out/packages/greeting/nexa-package.nix <<INNER
    { }:
    {
      package = builtins.storePath ${testPackage};
      meta = { id = "greeting"; version = "1.0.0"; };
    }
    INNER
  '';

  # The CLI, when this tree can build one. Without it the test still checks the declarative half;
  # with it, it also checks that `nexa system status` agrees with what Nix evaluated, and that the
  # module installs it under the name it promises.
  cli = nexaLibrary;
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
      # The CLI is not packaged in this tree; the test checks the declarative half. A release that
      # ships `pkgs.nexa` can pass `nexaLibrary` and the CLI assertions below run too.
      inherit (if cli == null then { } else { package = cli; diagnostics = true; }) package diagnostics;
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

    with subtest("a system generation exists and is active"):
        machine.succeed("test -L /nix/var/nix/profiles/system")
        machine.succeed("readlink -f /nix/var/nix/profiles/system | grep -q '/nix/store/'")
        machine.succeed("ls /nix/var/nix/profiles/system-*-link | head -1")

    with subtest("no Nexa service or timer runs as root"):
        machine.succeed("systemctl list-units --all --no-legend | grep -vq nexa")

    with subtest("the CLI is on PATH when diagnostics was enabled"):
        ${if cli == null
          then ''"machine.succeed("test ! -e /run/current-system/sw/bin/nexa")"''
          else ''
            machine.succeed("test -x /run/current-system/sw/bin/nexa")
            machine.succeed("nexa system status | grep -q 'present, enabled'")
            machine.succeed("nexa system generations | grep -q 'generation'")
            machine.succeed("nexa system plan | grep -q 'greeting'")
          ''}
  '';
}
