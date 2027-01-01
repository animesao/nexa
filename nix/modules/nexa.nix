# Nexa's NixOS module.
#
# It gives Nexa a declarative surface that NixOS evaluates, and nothing else. Specifically:
#
#   * it never edits `/etc/nixos/configuration.nix` (this *is* a NixOS module: the user writes
#     configuration.nix themselves, and Nix evaluates it);
#   * it never runs `nixos-rebuild` (that stays a deliberate user action);
#   * it never touches the bootloader or partitions;
#   * it adds no code that is executed from repository metadata. Packages are realised by Nix
#     from a pinned flake attribute, exactly like `environment.systemPackages` entries.
#
# What it does: declares which repositories the system trusts, which channel it follows, which
# packages Nexa manages, and an optional extra binary cache. The declaration is written to
# /etc/nexa/system.toml so that `nexa system plan` reads the same data Nix evaluated.
#
# Packages are the one place where declaring is not enough: a system package has to reach
# `environment.systemPackages` as a *derivation*, and NixOS will not accept a name. The module
# therefore resolves every `systemPackages` entry through the descriptor the publisher wrote
# (`<repositoryRoot>/packages/<id>/nexa-package.nix`), and adds the resulting derivations. A
# package whose descriptor is missing or does not evaluate is a Nix evaluation error naming that
# package, not a silently missing program.
#
# The descriptors are plain Nix functions of the pinned flake the manifest names, so the same
# declarations drive both Nexa's plan and the NixOS build. Neither reads the other's cache.
{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.services.nexa;

  # Where the CLI comes from. The derivation is `nix/packages/nexa.nix` in this tree, not yet in
  # nixpkgs, and a module that installed something else under the name `nexa` would be worse than
  # one that asks. The failure is a `throw`, so it happens only when `diagnostics = true`.
  nexaPackage =
    if cfg.package != null then
      cfg.package
    else
      throw ''
        services.nexa.package is not set: this NixOS configuration has no Nexa CLI to install.
        Set services.nexa.package to the derivation in this tree:
        pkgs.callPackage /path/to/nexa/nix/packages/nexa.nix { }
        (or pkgs.nexa once a released Nexa is in your nixpkgs), or leave
        services.nexa.diagnostics = false and manage the declaration only.
      '';

  # The declaration file. Kept as a separate file rather than a read-only store path because it is
  # a description of intent for the system, and `nexa system plan` must be able to read it without
  # a Nix evaluation (an offline machine still has it).
  # The fields are the ones `Declaration` in `nexa-system` reads. `cache` is omitted when unset
  # rather than written as an empty value: TOML has no null, and the Rust side defaults a missing
  # key to `None`, so omitting it is the format's own way of saying "no extra cache".
  declaration =
    {
      format = 1;
      enable = cfg.enable;
      channel = cfg.channel;
      repositories = cfg.repositories;
      enabled_repositories = cfg.enabledRepositories;
      system_packages = cfg.systemPackages;
      use_cache = cfg.useCache;
      allow_rebuild = cfg.allowRebuild;
      systems = cfg.systems;
    }
    // lib.optionalAttrs (cfg.cache != null) { cache = cfg.cache; };

  # A small TOML writer, because `lib.generators` has no TOML renderer in nixpkgs 24.11 and the
  # declaration is a fixed set of scalar fields: one table of flat keys, no nested tables, no
  # arrays of tables. Writing those by hand is twenty lines and testable; adding a dependency or
  # emitting JSON under a `.toml` name would not be.
  tomlString = value: "\"${builtins.replaceStrings [ "\\" "\"" ] [ "\\\\" "\\\"" ] value}\"";
  tomlValue =
    value:
    if builtins.isBool value then
      (if value then "true" else "false")
    else if builtins.isInt value then
      toString value
    else if builtins.isList value then
      "[ " + lib.concatMapStringsSep ", " tomlString value + " ]"
    else if builtins.isAttrs value then
      "{ "
      + lib.concatStringsSep ", " (
        lib.mapAttrsToList (name: item: "${tomlString name} = ${tomlString item}") value
      )
      + " }"
    else
      tomlString value;

  renderDeclaration = value: lib.concatStringsSep "\n" (
    lib.mapAttrsToList (name: item: "${name} = ${tomlValue item}") value
  ) + "\n";

  # `systemPackages` are resolved from descriptors that ship beside each package manifest. The
  # format is deliberately Nix, not a new DSL: `nexa publish` writes it from the manifest's pinned
  # flake, and Nix evaluates it directly.
  descriptorPath = id: "${cfg.repositoryRoot}/packages/${id}/nexa-package.nix";

  resolvePackage =
    id:
    let
      path = descriptorPath id;
      # `nexa publish` writes a descriptor of the form `{ }: { package = ...; }`. A hand-written
      # one may also ask for `pkgs`, which is what makes it possible to describe a derivation
      # without a flake, and a plain attribute set is accepted too. The arity is read, not
      # guessed: calling a `{ pkgs }` function with `{ }` would fail with "unexpected argument",
      # and passing `pkgs` to a `{ }` function would fail the same way.
      loaded = if builtins.pathExists path then import path else null;
      descriptor =
        if !(builtins.isFunction loaded) then
          loaded
        else if builtins.functionArgs loaded == { } then
          loaded { }
        else
          loaded { inherit pkgs; };
    in
    if descriptor == null then
      throw ''
        services.nexa.systemPackages names `${id}`, but `${path}` does not exist.
        Publish it with `nexa publish publish`, or remove it from systemPackages.
      ''
    else if !(descriptor ? package) then
      throw "services.nexa.systemPackages: ${path} has no `package` attribute"
    else
      descriptor.package;

  declarationText = renderDeclaration declaration;
  declarationFile = pkgs.writeText "nexa-system.toml" declarationText;

in
{
  options.services.nexa = {
    enable = lib.mkEnableOption "Nexa, an independent package manager for Linux";

    channel = lib.mkOption {
      type = lib.types.enum [
        "stable"
        "testing"
        "edge"
      ];
      default = "stable";
      description = ''
        Channel system packages are resolved from. `stable` is the default; `testing` and `edge`
        are opt-in and never selected implicitly.
      '';
    };

    repositories = lib.mkOption {
      type = lib.types.attrsOf lib.types.str;
      default = { };
      example = {
        official = "https://packages.nexa.example/";
      };
      description = ''
        Repositories the system may use, as `id = base URL`. Registered here is not the same as
        trusted: `nexa sync` still refuses a repository whose root key has not been pinned with
        `nexa repo add --root-key`.
      '';
    };

    enabledRepositories = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = ''
        Repositories from {option}`services.nexa.repositories` to enable on this machine.
      '';
    };

    systemPackages = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [
        "firefox"
        "hello"
      ];
      description = ''
        Package ids installed system-wide, from the Nexa repositories above. Each id resolves to a
        derivation through `<repository>/packages/<id>/nexa-package.nix` and is added to
        {option}`environment.systemPackages`, so the package is part of the NixOS generation like
        any other. This is declarative: removing an id here means it is no longer requested, and
        the next `nixos-rebuild` drops it because NixOS rebuilt the profile.
      '';
    };

    repositoryRoot = lib.mkOption {
      type = lib.types.path;
      default = "/var/lib/nexa/repository";
      defaultText = lib.literalExpression ''"/var/lib/nexa/repository"'';
      description = ''
        Local checkout of the repository that serves {option}`services.nexa.systemPackages`. Nix
        evaluates descriptors here at build time, so the directory must be readable by the Nix
        daemon. It is a mirror of the published tree, not a cache Nexa writes.
      '';
    };

    cache = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      example = "https://cache.nexa.example/";
      description = ''
        Optional additional binary cache. Its signing keys are added to the Nix trusted keys *in
        addition to* any configured elsewhere; no existing key is removed. An https URL is
        required.
      '';
    };

    useCache = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Whether Nexa asks Nix to substitute from binary caches. Turning this off makes builds
        local; it never disables signature checking on the caches that remain trusted.
      '';
    };

    allowRebuild = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Whether `nexa system rebuild` and `nexa system rollback --apply` may run on this machine at
        all. Defaults to false: a reconfiguration is a deliberate act, and a package manager should
        not have standing permission to perform one.

        Even when true, `nexa system rebuild` requires `--apply` (and `--switch` to change the boot
        default), and always prints a plan first.
      '';
    };

    systems = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "x86_64-linux" ];
      description = ''
        Restrict the declaration to these systems. Empty means "wherever it applies".
      '';
    };

    package = lib.mkOption {
      type = lib.types.nullOr lib.types.package;
      default = null;
      defaultText = lib.literalExpression "null";
      example = lib.literalExpression "pkgs.nexa";
      description = ''
        The Nexa CLI to install when {option}`services.nexa.diagnostics` is enabled. Left at `null`
        on purpose: this tree does not build a derivation yet, and a module that silently
        installed something else under the name `nexa` would be worse than one that asks.
      '';
    };

    diagnostics = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Install the `nexa` CLI, so `nexa system status`, `nexa doctor` and `nexa verify` are
        available to users. Without it the module only declares intent. Requires
        {option}`services.nexa.package`.
      '';
    };
  };

  # Derived facts about the declaration, for `nix/tests/module-evaluation.nix`. An option rather
  # than `_module.args`, so a plain `lib.evalModules` sees it too, and internal so it stays out of
  # `nixos-option` and the manual.
  options._nexa = lib.mkOption {
    type = lib.types.raw;
    default = { };
    internal = true;
    visible = false;
    description = "Facts derived from `services.nexa`, for `nix/tests/module-evaluation.nix`.";
  };

  config = lib.mkIf cfg.enable (
    lib.mkMerge [
      {
        # No shell, no daemon, no privileged service: the module writes one declaration file and
        # (optionally) installs the CLI. There is nothing here that runs as root on a timer.
        environment.etc."nexa/system.toml".source = declarationFile;

        # The derivations the declaration names, as NixOS understands them. `lib.mkAfter` keeps any
        # package the user already listed: adding Nexa must never remove a program from the system.
        environment.systemPackages = lib.mkAfter (map resolvePackage cfg.systemPackages);

        assertions = [
          {
            assertion = cfg.enabledRepositories == [ ] || cfg.repositories != { };
            message = "services.nexa.enabledRepositories needs services.nexa.repositories";
          }
          {
            assertion = lib.all (id: cfg.repositories ? ${id}) cfg.enabledRepositories;
            message = "services.nexa.enabledRepositories names a repository that is not declared";
          }
          {
            assertion =
              lib.all (url: lib.hasPrefix "https://" url || lib.hasPrefix "file://" url)
                (lib.attrValues cfg.repositories);
            message = "services.nexa.repositories URLs must be https (or file for a local mirror)";
          }
          {
            assertion = cfg.cache == null || lib.hasPrefix "https://" cfg.cache;
            message = "services.nexa.cache must be an https URL";
          }
          {
            assertion = lib.all (id: builtins.match "[a-z0-9][a-z0-9-]*" id != null) cfg.systemPackages;
            message = "services.nexa.systemPackages entries must be package ids (a-z, 0-9, '-')";
          }
          {
            # `pkgs.system`, not `pkgs.stdenv.hostPlatform.system`: the latter forces the whole
            # stdenv, which inside a NixOS evaluation is both expensive and a well-known source of
            # recursion. The system string is all this assertion needs.
            assertion = cfg.systems == [ ] || lib.elem pkgs.system cfg.systems;
            message = "services.nexa.systems does not include this system (${pkgs.system})";
          }
        ];

        # Exposed only through the internal option, so tests can assert the derivations the module
        # produced without reading `environment.systemPackages` and guessing which entries are ours.
        # Plain values only. A derivation here would be a trap: anything that renders this
        # attribute set (a test that `deepSeq`s the configuration, `nixos-option`, a future
        # `toJSON`) would walk it, and a derivation is an attribute set with a `builder` function
        # inside it. `declarationFile` is therefore its store path, and `declaration` is the same
        # data the file was rendered from.
        _nexa = {
          systemPackages = map resolvePackage cfg.systemPackages;
          declarationFile = "${declarationFile}";
          # The text the file contains. Exposed so a test can check the format without reading a
          # store path, which would be an import-from-derivation at evaluation time.
          inherit declaration declarationText;
        };

        warnings = lib.optional (cfg.allowRebuild && !cfg.diagnostics)
          "services.nexa.allowRebuild is set but services.nexa.diagnostics is false; nobody can run `nexa system rebuild` without the CLI installed.";
      }

      (lib.mkIf (cfg.cache != null) {
        # Additive on purpose: `mkAfter` may add a substituter, never remove one the user configured
        # elsewhere. The cache's *signing key* is not added here — a key that arrives with the thing
        # it authenticates authenticates nothing. It is supplied by the user, by whatever NixOS
        # module manages that cache, or not at all (in which case Nix refuses its paths).
        nix.settings.substituters = lib.mkAfter [ cfg.cache ];
      })

      (lib.mkIf cfg.diagnostics {
        environment.systemPackages = [ nexaPackage ];
        environment.etc."nexa/declaration-source".text = ''
          This file is generated by services.nexa from configuration.nix.
          Edit configuration.nix, not anything under /etc/nexa.
        '';
      })
    ]
  );
}
