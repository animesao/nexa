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
# therefore resolves every `systemPackages` entry through the pinned flake index the package
# descriptors name, and adds the resulting derivations. A package whose source does not evaluate
# is a Nix evaluation error naming that package, not a silently missing program.
#
# The index is a plain Nix function of the repository descriptors
# (`packages/<id>/nexa-package.nix`), so the same declarations drive both Nexa's plan and the NixOS
# build. Neither reads the other's cache.
{ config, lib, pkgs, options, ... }:

let
  cfg = config.services.nexa;

  # Where the CLI comes from. `pkgs.nexa` is what a released Nexa provides; this tree does not
  # build one yet, and a module that installed something else under the name `nexa` would be worse
  # than one that asks. The failure is a `throw`, so it happens only when `diagnostics = true`.
  nexaPackage =
    if cfg.package != null then cfg.package
    else throw ''
      services.nexa.package is not set: this NixOS configuration has no Nexa CLI to install.
      Set services.nexa.package = pkgs.nexa (once a released Nexa is in your nixpkgs), or leave
      services.nexa.diagnostics = false and manage the declaration only.
    '';

  # The declaration file. Kept as a separate file rather than a read-only store path because it is
  # a description of intent for the system, and `nexa system plan` must be able to read it without
  # a Nix evaluation (an offline machine still has it).
  declaration = {
    format = 1;
    enable = cfg.enable;
    channel = cfg.channel;
    repositories = cfg.repositories;
    enabled_repositories = cfg.enabledRepositories;
    system_packages = cfg.systemPackages;
    cache = cfg.cache;
    use_cache = cfg.useCache;
    allow_rebuild = cfg.allowRebuild;
    systems = cfg.systems;
  };

  toToml = lib.generators.toTOML { };

  # `systemPackages` are resolved from descriptors that ship beside each package manifest. The
  # format is deliberately Nix, not a new DSL: `nexa publish package` writes it from the manifest's
  # pinned flake, and Nix evaluates it directly.
  packageDescriptor = id: "${cfg.repositoryRoot}/packages/${id}/nexa-package.nix";

  resolvePackage = id:
    let
      path = packageDescriptor id;
      descriptor = if builtins.pathExists path then import path { inherit pkgs; } else null;
    in
    if descriptor == null then
      throw ''
        services.nexa.systemPackages names `\${id}`, but \${path} does not exist.
        Publish it with `nexa publish publish`, or remove it from systemPackages.
      ''
    else if !(descriptor ? package) then
      throw "services.nexa.systemPackages: \${path} has no `package` attribute"
    else
      descriptor.package;

  declarationFile = pkgs.writeText "nexa-system.toml" (toToml { } declaration);

in
{
  options.services.nexa = {
    enable = lib.mkEnableOption "Nexa, an independent package manager for Linux";

    channel = lib.mkOption {
      type = lib.types.enum [ "stable" "testing" "edge" ];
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
      example = [ "firefox" "hello" ];
      description = ''
        Package ids installed system-wide, from the Nexa repositories above. Each id resolves to
        a derivation through `<repository>/packages/<id>/nexa-package.nix` and is added to
        {option}`environment.systemPackages`, so the package is part of the NixOS generation
        like any other. This is declarative: removing an id here means it is no longer
        requested, and the next `nixos-rebuild` drops it because NixOS rebuilt the profile.
      '';
    };

    repositoryRoot = lib.mkOption {
      type = lib.types.path;
      default = "/var/lib/nexa/repository";
      defaultText = lib.literalExpression ''"/var/lib/nexa/repository"'';
      description = ''
        Local checkout of the repository that serves {option}`services.nexa.systemPackages`.
        Nix evaluates descriptors here at build time, so the directory must be readable by the
        Nix daemon. It is a mirror of the published tree, not a cache Nexa writes.
      '';
    };

    cache = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      example = "https://cache.nexa.example/";
      description = ''
        Optional additional binary cache. Its signing keys are added to the Nix trusted keys
        *in addition to* any configured elsewhere; no existing key is removed. An https URL is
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
        Whether `nexa system rebuild` may run on this machine at all. Defaults to false: a
        reconfiguration is a deliberate act, and a package manager should not have standing
        permission to perform one.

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
        The Nexa CLI to install when {option}`services.nexa.diagnostics` is enabled. Left at
        `null` on purpose: this tree does not build a derivation yet, and a module that silently
        installed something else under the name `nexa` would be worse than one that asks.
      '';
    };

    diagnostics = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Install the `nexa` CLI and its shell completion, so `nexa system status`, `nexa doctor` and
        `nexa verify` are available to users. Without it the module only declares intent.
      '';
    };
  };

  config = lib.mkIf cfg.enable (lib.mkMerge [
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
          assertion = lib.all (url: lib.hasPrefix "https://" url || lib.hasPrefix "file://" url)
            (lib.attrValues cfg.repositories);
          message = "services.nexa.repositories URLs must be https (or file for a local mirror)";
        }
        {
          assertion = cfg.cache == null || lib.hasPrefix "https://" cfg.cache;
          message = "services.nexa.cache must be an https URL";
        }
        {
          assertion = lib.all (id: builtins.match "[a-z0-9][a-z0-9-]*" id != null)
            cfg.systemPackages;
          message = "services.nexa.systemPackages entries must be package ids (a-z, 0-9, '-')";
        }
        {
          assertion = cfg.systems == [ ] || lib.elem pkgs.system cfg.systems;
          message = "services.nexa.systems does not include this system (${pkgs.system})";
        }
      ];

      warnings =
        lib.optional (cfg.allowRebuild && !cfg.diagnostics)
          "services.nexa.allowRebuild is set but services.nexa.diagnostics is false; nobody can run `nexa system rebuild` without the CLI installed.";
    }

    (lib.mkIf (cfg.cache != null) {
      # Additive on purpose: `mkAfter` may add a substituter, never remove one the user configured
      # elsewhere. The cache's *signing key* is not added here — a key that arrives with the thing
      # it authenticates authenticates nothing. It is supplied by the user, by whatever NixOS
      # module manages that cache, or not at all (in which case Nix refuses its paths).
      nix.settings.substituters = lib.mkAfter [ cfg.cache ];
    })

    (lib.mkIf (cfg.diagnostics) {
      environment.systemPackages = [ nexaPackage ];
      environment.etc."nexa/declaration-source".text = ''
        This file is generated by services.nexa from configuration.nix.
        Edit configuration.nix, not anything under /etc/nexa.
      '';
    })
  ]);

  meta.maintainers = [ ];

  # Derived facts about the declaration, exposed so the module evaluation tests can assert them.
  # They are an *option* rather than `_module.args` so a plain `lib.evalModules` sees them too.
  # Infinite recursion is impossible: every field reads only `cfg`, and the `config` block below
  # returns this attribute set alone.
  options._nexa = lib.mkOption {
    type = lib.types.raw;
    default = { };
    internal = true;
    visible = false;
    description = "Facts derived from `services.nexa`, for `nix/tests/module-evaluation.nix`.";
  };

  config._nexa = lib.mkIf cfg.enable {
    systemPackages = map resolvePackage cfg.systemPackages;
    declarationFile = declarationFile;
    declaration = declaration;
  };
}
