# `pkgs.nexa` — the Nexa command-line interface, built from this workspace.
#
# Use it from a NixOS configuration or an overlay:
#
#   services.nexa.package = pkgs.callPackage /path/to/nexa/nix/packages/nexa.nix { };
#
# The build is offline against Cargo.lock: every crate version is pinned in that file, so the
# derivation does not fetch crates at evaluation or build time.
{
  lib,
  rustPlatform,
}:

let
  workspace = lib.importTOML ../../Cargo.toml;
  version = workspace.workspace.package.version;
in
rustPlatform.buildRustPackage {
  pname = "nexa";
  inherit version;

  # Only the tracked tree: build artefacts in `target/` stay out of the store.
  src = lib.cleanSource ../..;

  cargoLock.lockFile = ../../Cargo.lock;

  # Build the CLI package and both of its binaries (`nexa` and `nexa-build`). The other workspace
  # members are its libraries and are built as dependencies.
  buildAndTestSubdir = "apps/nexa-cli";

  # The integration tests expect a Unix shell and scripted fake package managers, which the Nix
  # build sandbox does not provide; CI runs the full suite on Linux.
  doCheck = false;

  meta = {
    description = "Nexa Package System — an independent package manager for Linux";
    homepage = "https://github.com/animesao/nexa";
    license = with lib.licenses; [ asl20 mit ];
    mainProgram = "nexa";
    platforms = lib.platforms.linux;
  };
}
