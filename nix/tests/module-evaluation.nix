# Module evaluation tests for `nix/modules/nexa.nix`.
#
# Two evaluations of the same module, because the interesting facts live on different sides:
#
#   1. A *build* of the module body with a stub `systemPackages`, which produces the options, the
#      declaration file and the `environment.systemPackages` entries. This catches option types,
#      assertion *values* and the file the module writes.
#   2. A *configuration evaluation* through the NixOS module system (`nixos/modules/module-list.nix`),
#      which is what makes assertions fatal. A configuration whose assertions fail does not
#      evaluate, which is the property a user relies on.
#
# Neither boots anything. `nixos/tests/nexa-vm.nix` is the boot test, and it is a separate
# derivation on purpose so this one can run in every CI job.
#
#   nix-build nix/tests/module-evaluation.nix -A report
{
  pkgs ? import <nixpkgs> { },
  # nixpkgs used for the NixOS-level cases. Separate from `pkgs` so a caller can evaluate the module
  # against one nixpkgs while using another only for the NixOS library, which is what a CI job that
  # pins nixpkgs by revision ends up doing.
  nixpkgs ? pkgs.path,
}:

let
  lib = pkgs.lib;

  # A repository tree shaped like the one `nexa publish` writes:
  # `packages/<id>/nexa-package.nix`, evaluating to an attribute set with a `package` derivation.
  fakeRepository = pkgs.runCommand "nexa-fake-repository" { } ''
    mkdir -p $out/packages/hello $out/packages/other
    cat > $out/packages/hello/nexa-package.nix <<INNER
    { }:
    {
      package = builtins.toFile "hello" "hello 1.0.0";
      meta = { id = "hello"; version = "1.0.0"; };
    }
    INNER
    cp $out/packages/hello/nexa-package.nix $out/packages/other/nexa-package.nix
  '';

  # The subset of NixOS options the module writes to. Declared here so the build evaluation does not
  # need the whole of `nixos/modules`, which cannot be evaluated outside a system.
  stubs = {
    options = {
      environment.etc = lib.mkOption {
        type = lib.types.attrs;
        default = { };
      };
      environment.systemPackages = lib.mkOption {
        type = lib.types.listOf lib.types.raw;
        default = [ ];
      };
      nix.settings = lib.mkOption {
        type = lib.types.attrs;
        default = { };
      };
    };
  };

  derive = userConfig: (lib.evalModules {
    modules = [
      ./../modules/nexa.nix
      stubs
      userConfig
    ];
  }).config;

  # A full NixOS configuration: assertions are enforced, option types are NixOS's own.
  nixosLib = (import nixpkgs { system = pkgs.system; }).lib;

  nixos = userConfig: (nixosLib.nixosSystem {
    system = pkgs.system;
    modules = [
      ./../modules/nexa.nix
      {
        boot.loader.grub.enable = false;
        fileSystems."/" = {
          device = "/dev/null";
          fsType = "ext4";
        };
        system.stateVersion = "24.11";
      }
      userConfig
    ];
  }).config;

  throws = expression:
    let result = builtins.tryEval (builtins.deepSeq expression true);
    in !result.success;

  failedAssertions = config: lib.filter (a: !a.assertion) (config.assertions or [ ]);

  buildCases = {
    disabled_by_default = {
      config = derive { };
      expect = config:
        assert config.services.nexa.enable == false;
        assert !(config.environment.etc ? "nexa/system.toml");
        assert config.environment.systemPackages == [ ];
        true;
    };

    enabled_writes_the_declaration = {
      config = derive {
        services.nexa = {
          enable = true;
          channel = "testing";
          repositories.official = "https://packages.example.org/";
          enabledRepositories = [ "official" ];
          systemPackages = [ "hello" ];
          repositoryRoot = fakeRepository;
        };
      };
      expect = config:
        assert config.environment.etc ? "nexa/system.toml";
        assert config._nexa.declaration.channel == "testing";
        assert config._nexa.declaration.system_packages == [ "hello" ];
        assert lib.length config._nexa.systemPackages == 1;
        assert lib.length config.environment.systemPackages == 1;
        true;
    };

    enabled_without_packages = {
      config = derive { services.nexa.enable = true; };
      expect = config:
        assert config.environment.systemPackages == [ ];
        assert config._nexa.declaration.system_packages == [ ];
        true;
    };

    several_packages_become_several_derivations = {
      config = derive {
        services.nexa = {
          enable = true;
          systemPackages = [ "hello" "other" ];
          repositoryRoot = fakeRepository;
        };
      };
      expect = config: lib.length config.environment.systemPackages == 2;
    };

    user_packages_are_not_removed = {
      config = derive {
        environment.systemPackages = [ fakeRepository ];
        services.nexa = {
          enable = true;
          systemPackages = [ "hello" ];
          repositoryRoot = fakeRepository;
        };
      };
      expect = config: lib.length config.environment.systemPackages == 2;
    };

    an_unknown_channel_is_refused = {
      attempt = throws (derive {
        services.nexa = {
          enable = true;
          channel = "nightly";
        };
      });
      expect = result: result;
    };

    an_enabled_repository_must_be_declared = {
      config = derive {
        services.nexa = {
          enable = true;
          enabledRepositories = [ "official" ];
        };
      };
      expect = config: lib.length (failedAssertions config) == 1;
    };

    a_plaintext_repository_url_is_refused = {
      config = derive {
        services.nexa = {
          enable = true;
          repositories.insecure = "http://packages.example.org/";
        };
      };
      expect = config: lib.length (failedAssertions config) == 1;
    };

    a_bad_package_id_is_refused = {
      config = derive {
        services.nexa = {
          enable = true;
          systemPackages = [ "../etc/passwd" ];
        };
      };
      expect = config: lib.length (failedAssertions config) == 1;
    };

    a_system_restriction_that_excludes_this_machine_is_refused = {
      config = derive {
        services.nexa = {
          enable = true;
          systems = [ "riscv64-linux" ];
        };
      };
      expect = config: lib.length (failedAssertions config) == 1;
    };

    diagnostics_without_a_package_says_so = {
      attempt = throws (derive {
        services.nexa = {
          enable = true;
          diagnostics = true;
        };
      });
      expect = result: result;
    };

    a_cache_adds_a_substituter_and_never_a_key = {
      config = derive {
        services.nexa = {
          enable = true;
          cache = "https://cache.example.org/";
        };
      };
      expect = config:
        assert lib.elem "https://cache.example.org/" (config.nix.settings.substituters or [ ]);
        assert !(config.nix.settings ? trusted-public-keys);
        true;
    };

    a_missing_descriptor_is_refused = {
      attempt = throws (derive {
        services.nexa = {
          enable = true;
          systemPackages = [ "absent" ];
          repositoryRoot = fakeRepository;
        };
      });
      expect = result: result;
    };

    allow_rebuild_without_diagnostics_warns = {
      config = derive {
        services.nexa = {
          enable = true;
          allowRebuild = true;
        };
      };
      expect = config: lib.length (config.warnings or [ ]) == 1;
    };
  };

  # The NixOS-level cases: an assertion that fails must stop the configuration from evaluating.
  systemCases = {
    a_valid_configuration_evaluates = {
      attempt = throws (nixos {
        services.nexa = {
          enable = true;
          repositories.official = "https://packages.example.org/";
          enabledRepositories = [ "official" ];
        };
      });
      expect = result: !result;
    };

    an_assertion_failure_stops_the_configuration = {
      attempt = throws (nixos {
        services.nexa = {
          enable = true;
          repositories.official = "http://packages.example.org/";
        };
      });
      expect = result: result;
    };
  };

  results = lib.mapAttrs
    (name: case:
      let
        passed =
          if case ? config then case.expect case.config else case.expect case.attempt;
      in
      { inherit name passed; })
    (buildCases // systemCases);

  failed = lib.filterAttrs (_: result: !result.passed) results;
  report = builtins.toJSON results;
in
{
  # A derivation that succeeds only if every case passed.
  report = pkgs.runCommand "nexa-module-evaluation-report" {
    passAsFile = [ "report" ];
    inherit report;
  } ''
    cp "$reportPath" "$out"
    if [ '${builtins.toJSON (lib.length (lib.attrNames failed))}' != "0" ]; then
      echo "failed module evaluation cases: ${builtins.toJSON (lib.attrNames failed)}" >&2
      cat "$out" >&2
      exit 1
    fi
  '';

  # The raw verdicts, for `nix-build -A results --json`.
  inherit results;
}
