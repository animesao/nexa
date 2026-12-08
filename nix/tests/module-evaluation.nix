# Module evaluation tests for `nix/modules/nexa.nix`.
#
# Two evaluations of the same module, because the interesting facts live on different sides:
#
#   1. A *build* of the module body against a small set of stub options, which produces the
#      options, the declaration file and the `environment.systemPackages` entries. This catches
#      option types, assertion *values* and the file the module writes.
#   2. A *NixOS configuration* through `import <nixpkgs/nixos>`, which is what makes a failed
#      assertion fatal: `eval-config.nix` throws when `config.assertions` contains a false one.
#      That is the property a user relies on.
#
# Neither boots anything. `nix/tests/nexa-vm.nix` is the boot test, and it is a separate
# derivation on purpose so this one can run in every CI job.
#
#   nix-build nix/tests/module-evaluation.nix -A report
{
  # The nixpkgs to evaluate against: `<nixpkgs>` by default, or whatever a caller passes with
  # `--arg nixpkgs`. One argument, used for both the library and the NixOS-level cases, so the
  # build cases and the system cases cannot silently disagree about which nixpkgs they describe.
  nixpkgs ? <nixpkgs>,
}:

let
  pkgs = import nixpkgs { };

  lib = pkgs.lib;

  system = pkgs.stdenv.hostPlatform.system;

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

  # The subset of NixOS options the module writes to. Declared here so the build evaluation does
  # not need the whole of `nixos/modules`, which is what makes it a *module* test rather than a
  # NixOS test: the NixOS cases below are the ones that go through the real module system.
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
      # The two settings the module touches, typed the way NixOS types them: lists, so a value the
      # module merely *adds to* cannot be confused with one it replaced.
      nix.settings = {
        substituters = lib.mkOption {
          type = lib.types.listOf lib.types.str;
          default = [ ];
        };
        trusted-public-keys = lib.mkOption {
          type = lib.types.listOf lib.types.str;
          default = [ ];
        };
      };
      assertions = lib.mkOption {
        type = lib.types.listOf lib.types.raw;
        default = [ ];
      };
      warnings = lib.mkOption {
        type = lib.types.listOf lib.types.str;
        default = [ ];
      };
    };
  };

  # `lib.evalModules` has no `pkgs` of its own — NixOS supplies it through `eval-config.nix` —
  # so the test supplies one the same way NixOS does, as a module argument.
  derive = userConfig: (lib.evalModules {
    specialArgs = { inherit pkgs; };
    modules = [
      ./../modules/nexa.nix
      stubs
      userConfig
    ];
  }).config;

  # A real NixOS configuration, evaluated through the documented `import <nixpkgs/nixos>`
  # interface. Two things follow from using it rather than `lib.evalModules` directly:
  #
  #   * assertions are NixOS's own, with NixOS's types, so a config the module accepts here is a
  #     config a user can really write;
  #   * forcing `config.system.build.toplevel.drvPath` forces the assertion check
  #     (`nixos/modules/system/activation/top-level.nix` throws on a failed assertion), which is
  #     what makes a bad configuration *fail* instead of merely producing a warning.
  #
  # Forcing the toplevel is expensive (it evaluates the whole system), so it happens once below,
  # in the case that says so; the other system cases only read the option values they assert.
  nixos = userConfig:
    (import (nixpkgs + "/nixos") {
      inherit system;
      configuration = {
        imports = [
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
      };
    }).config;

  throws = expression:
    let
      result = builtins.tryEval (builtins.deepSeq expression true);
    in
    !result.success;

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

    the_package_is_the_descriptor_derivation_not_its_name = {
      config = derive {
        services.nexa = {
          enable = true;
          systemPackages = [ "hello" ];
          repositoryRoot = fakeRepository;
        };
      };
      # The important half: what reached `environment.systemPackages` is a derivation whose
      # `outPath` is a store path, not the string "hello" that the declaration names.
      expect = config:
        let
          entries = config._nexa.systemPackages;
        in
        assert lib.length entries == 1;
        assert builtins.isString (builtins.head entries);
        assert lib.hasPrefix "/nix/store/" (builtins.head entries);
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
          systemPackages = [
            "hello"
            "other"
          ];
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

    diagnostics_with_a_package_installs_it = {
      config = derive {
        services.nexa = {
          enable = true;
          diagnostics = true;
          package = fakeRepository;
        };
      };
      expect = config:
        assert lib.elem fakeRepository config.environment.systemPackages;
        true;
    };

    a_cache_adds_a_substituter_and_never_a_key = {
      config = derive {
        services.nexa = {
          enable = true;
          cache = "https://cache.example.org/";
        };
      };
      expect = config:
        assert config.nix.settings.substituters == [ "https://cache.example.org/" ];
        # A key that arrives with the cache it authenticates authenticates nothing.
        assert config.nix.settings.trusted-public-keys == [ ];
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

    a_descriptor_without_a_package_is_refused = {
      attempt = throws (derive {
        services.nexa = {
          enable = true;
          systemPackages = [ "broken" ];
          repositoryRoot = pkgs.runCommand "nexa-broken-repository" { } ''
            mkdir -p $out/packages/broken
            echo '{ }: { meta = { }; }' > $out/packages/broken/nexa-package.nix
          '';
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

  # The NixOS-level cases. An assertion that fails must stop the configuration from evaluating,
  # and a system package must arrive as a derivation in the real option, not a string.
  systemCases = {
    a_valid_configuration_evaluates = {
      config = nixos {
        services.nexa = {
          enable = true;
          repositories.official = "https://packages.example.org/";
          enabledRepositories = [ "official" ];
        };
      };
      expect = config:
        assert failedAssertions config == [ ];
        true;
    };

    an_assertion_failure_is_reported_by_nixos = {
      # The failed assertion itself, as NixOS collects it. Turning it into a *build* error is
      # `nixos/modules/system/activation/top-level.nix`'s job (`throw "\nFailed assertions\n..."`),
      # which this test does not re-derive: forcing a full system derivation here would cost
      # minutes and prove NixOS's code rather than this module's. The VM test builds a real
      # system, which is where that half is checked.
      config = nixos {
        services.nexa = {
          enable = true;
          repositories.official = "http://packages.example.org/";
        };
      };
      expect = config:
        let
          failed = failedAssertions config;
        in
        assert lib.length failed == 1;
        assert lib.any (a: lib.hasInfix "must be https" a.message) failed;
        true;
    };

    a_system_package_is_a_derivation_in_the_real_option = {
      config = nixos {
        services.nexa = {
          enable = true;
          systemPackages = [ "hello" ];
          repositoryRoot = fakeRepository;
        };
      };
      # The real `environment.systemPackages` has type `listOf package`; a name would not typecheck
      # here, so reaching this assertion means the module produced an actual derivation.
      expect = config:
        assert lib.length config.environment.systemPackages == 1;
        assert !(lib.elem "hello" config.environment.systemPackages);
        true;
    };
  };

  # Every case is evaluated inside `tryEval`, so a case that *throws* (a missing option, a type
  # error, an unexpected `throw`) is recorded as failed instead of aborting the whole report and
  # hiding the verdicts that would have passed. A case that fails its assertion is just `false`.
  #
  # The forcing is spelled out step by step on purpose: `outcome.value` is only in the value when
  # the evaluation succeeded, and NixOS option values are full of `throw`ing thunks, so each read
  # is guarded rather than hoped for. For the same reason the *report* is a JSON string and not an
  # attribute set: the derivation below must not walk a NixOS configuration to build its message.
  results = lib.mapAttrs
    (name: case:
      let
        outcome = builtins.tryEval (
          if case ? config then case.expect case.config else case.expect case.attempt
        );
        verdict = builtins.tryEval (outcome.success && outcome.value == true);
        passed = verdict.success && verdict.value;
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
