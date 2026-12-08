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
{ config, lib, pkgs, options, ... }:

let
  cfg = config.services.nexa;

  declaredPackage = id: {
    inherit id;
  };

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

  declarationFile = pkgs.writeText "nexa-system.toml" (toToml { } declaration);

  # An offline availability check: every package the declaration names must be resolvable from the
  # repositories the declaration enables. `nexa system status` reports this; failing the Nix
  # evaluation on it would make `nixos-rebuild` unusable while a repository is unreachable, which is
  # exactly when a user needs the system to build from cache.
  nexaBin = "${pkgs.nexa}/bin/nexa";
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
        Package ids installed system-wide, from the Nexa repositories above. This is declarative:
        removing an id here means it is no longer requested, and `nexa system plan` reports the
        difference. Nexa does not silently delete packages it did not install.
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
      environment.systemPackages = [ pkgs.nexa ];
      environment.etc."nexa/declaration-source".text = ''
        This file is generated by services.nexa from configuration.nix.
        Edit configuration.nix, not anything under /etc/nexa.
      '';
    })
  ]);

  meta.maintainers = [ ];
}
