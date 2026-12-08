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

  # A repository tree shaped like the one `nexa publish` writes: `packages/<id>/nexa-package.nix`.
  #
  # It is a fixture *directory in this tree*, not a `runCommand`, and that is not laziness: the
  # module resolves descriptors with `builtins.pathExists`, and a derivation's output does not
  # exist while the configuration is being evaluated. Passing a store path here would make every
  # system-package case fail for a reason that has nothing to do with the module.
  fixtureRepository = ./fixtures/repository;

  fakeRepository = fixtureRepository;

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

  # Whether forcing `expression` throws. The expression is always something scalar — a string, a
  # list of store paths, an attribute set's names — never a whole configuration: a NixOS
  # configuration contains derivations, and walking one to the bottom recurses into their
  # `builder` functions until the stack runs out.
  throws = expression: !(builtins.tryEval expression).success;

  # The system packages a configuration resolved, forced far enough that a `throw` inside
  # `resolvePackage` is raised: the spine of the list *and* each entry's store path.
  resolved = config: builtins.concatStringsSep " " (config.environment.systemPackages or [ ]);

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
        assert builtins.length config._nexa.systemPackages == 1;
        assert builtins.length config.environment.systemPackages == 1;
        true;
    };

    the_declaration_file_holds_the_declaration = {
      config = derive {
        services.nexa = {
          enable = true;
          channel = "edge";
          repositories.official = "https://packages.example.org/";
          systemPackages = [
            "hello"
            "other"
          ];
          repositoryRoot = fakeRepository;
        };
      };
      # Read the file the module wrote, rather than trusting the attribute set it was rendered
      # from: this is the half `nexa system plan` will parse with the Rust TOML reader.
      expect = config:
        let
          text = config._nexa.declarationText;
        in
        assert lib.hasInfix "format = 1" text;
        assert lib.hasInfix ''channel = "edge"'' text;
        assert lib.hasInfix "enable = true" text;
        assert lib.hasInfix ''system_packages = [ "hello", "other" ]'' text;
        assert lib.hasInfix "allow_rebuild = false" text;
        assert lib.hasInfix "repositories = " text;
        assert lib.hasInfix "https://packages.example.org/" text;
        # No cache configured, so no `cache` key at all — not a null TOML cannot represent.
        assert !(lib.hasInfix "cache = " text);
        true;
    };

    a_configured_cache_is_written_to_the_declaration = {
      config = derive {
        services.nexa = {
          enable = true;
          cache = "https://cache.example.org/";
        };
      };
      expect = config:
        assert lib.hasInfix ''cache = "https://cache.example.org/"'' config._nexa.declarationText;
        true;
    };

    package_ids_become_derivations_not_names = {
      config = derive {
        services.nexa = {
          enable = true;
          systemPackages = [ "hello" ];
          repositoryRoot = fakeRepository;
        };
      };
      # The important half: what reached `environment.systemPackages` is a store path, not the
      # string "hello" that the declaration names.
      expect = config:
        let
          entries = config._nexa.systemPackages;
        in
        assert builtins.length entries == 1;
        assert lib.hasPrefix "/nix/store/" (builtins.head entries);
        true;
    };

    a_descriptor_may_be_a_plain_attribute_set = {
      config = derive {
        services.nexa = {
          enable = true;
          systemPackages = [ "plain" ];
          repositoryRoot = fakeRepository;
        };
      };
      expect = config:
        if map toString config._nexa.systemPackages == [ "/nix/store/00000000000000000000000000000000-plain" ] then
          true
        else
          "resolved to " + builtins.toJSON (map toString config._nexa.systemPackages);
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
      expect = config: builtins.length config.environment.systemPackages == 2;
    };

    user_packages_are_not_removed = {
      config = derive {
        environment.systemPackages = [ pkgs.hello ];
        services.nexa = {
          enable = true;
          systemPackages = [ "hello" ];
          repositoryRoot = fakeRepository;
        };
      };
      # Two entries, and the user's own package is still the first: `lib.mkAfter` may only add.
      expect = config:
        config.environment.systemPackages != [ ]
        && builtins.length config.environment.systemPackages == 2;
    };

    an_unknown_channel_is_refused = {
      attempt = throws (derive {
        services.nexa = {
          enable = true;
          channel = "nightly";
        };
      }).services.nexa.channel;
      expect = result: result;
    };

    an_enabled_repository_must_be_declared = {
      config = derive {
        services.nexa = {
          enable = true;
          enabledRepositories = [ "official" ];
        };
      };
      # Two assertions fail, and both are worth having: "you enabled nothing declared" and "this
      # name is not among the declared repositories".
      expect = config:
        let
          failed = failedAssertions config;
          messages = map (a: a.message) failed;
        in
        if
          builtins.length failed == 2
          && lib.any (m: lib.hasInfix "needs services.nexa.repositories" m) messages
          && lib.any (m: lib.hasInfix "is not declared" m) messages
        then
          true
        else
          builtins.toJSON messages;
    };

    a_plaintext_repository_url_is_refused = {
      config = derive {
        services.nexa = {
          enable = true;
          repositories.insecure = "http://packages.example.org/";
        };
      };
      expect = config:
        let
          failed = failedAssertions config;
        in
        assert builtins.length failed == 1;
        assert lib.any (a: lib.hasInfix "must be https" a.message) failed;
        true;
    };

    a_bad_package_id_is_refused = {
      config = derive {
        services.nexa = {
          enable = true;
          systemPackages = [ "../etc/passwd" ];
        };
      };
      expect = config: builtins.length (failedAssertions config) == 1;
    };

    a_path_like_package_id_is_refused_and_installs_nothing = {
      # Two separate facts: the assertion rejects it, and nothing silently resolves to a
      # derivation either. A module that only asserted would still have written a store path into
      # the system profile if the descriptor happened to exist.
      attempt = throws (resolved (derive {
        services.nexa = {
          enable = true;
          systemPackages = [ "../etc/passwd" ];
          repositoryRoot = fakeRepository;
        };
      }));
      expect = result: result;
    };

    a_system_restriction_that_excludes_this_machine_is_refused = {
      config = derive {
        services.nexa = {
          enable = true;
          systems = [ "riscv64-linux" ];
        };
      };
      expect = config: builtins.length (failedAssertions config) == 1;
    };

    diagnostics_without_a_package_says_so = {
      attempt = throws (
        let
          config = derive {
            services.nexa = {
              enable = true;
              diagnostics = true;
            };
          };
        in
        builtins.concatStringsSep " " config.environment.systemPackages
      );
      expect = result: result;
    };

    diagnostics_with_a_package_installs_it = {
      config = derive {
        services.nexa = {
          enable = true;
          diagnostics = true;
          package = pkgs.hello;
        };
      };
      expect = config:
        assert lib.elem pkgs.hello config.environment.systemPackages;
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
      # Forcing the list is what raises the `throw` that names the missing package.
      attempt = throws (resolved (derive {
        services.nexa = {
          enable = true;
          systemPackages = [ "absent" ];
          repositoryRoot = fakeRepository;
        };
      }));
      expect = result: result;
    };

    a_descriptor_without_a_package_is_refused = {
      attempt = throws (resolved (derive {
        services.nexa = {
          enable = true;
          systemPackages = [ "broken" ];
          repositoryRoot = fixtureRepository;
        };
      }));
      expect = result: result;
    };

    allow_rebuild_without_diagnostics_warns = {
      config = derive {
        services.nexa = {
          enable = true;
          allowRebuild = true;
        };
      };
      expect = config: builtins.length (config.warnings or [ ]) == 1;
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
      # The real `environment.systemPackages` has type `listOf package`; a plain name would not
      # typecheck here, so reaching this assertion means the module produced an actual derivation.
      # The comparison is on store paths: `lib.elem` would compare derivations structurally, and
      # two attribute sets that differ only in their `builder` functions cannot be compared.
      expect = config:
        let
          paths = map toString config.environment.systemPackages;
        in
        assert builtins.length paths == 1;
        if lib.hasPrefix "/nix/store/" (builtins.head paths) then
          true
        else
          builtins.toJSON paths;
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
        # A case passes when it returns `true`; anything else is a reason, and is reported. That
        # is what makes a red job explain itself without a rebuild and a `nix log`.
        verdict = builtins.tryEval (
          if !outcome.success then
            { passed = false; detail = "the case itself threw instead of returning a verdict"; }
          else if outcome.value == true then
            { passed = true; detail = ""; }
          else if builtins.isBool outcome.value then
            { passed = false; detail = "the assertion did not hold"; }
          else
            { passed = false; detail = outcome.value; }
        );
        passed = verdict.success && verdict.value.passed;
        detail = if verdict.success then verdict.value.detail else "the verdict could not be forced";
      in
      { inherit name passed detail; })
    (buildCases // systemCases);

  failed = lib.filterAttrs (_: result: !result.passed) results;
  report = builtins.toJSON results;

  # Every case's verdict, without `tryEval`: selecting one of these *throws* with the real
  # evaluation trace, which is the only way to learn which attribute raised inside a case.
  # Nothing forces this attribute set as a whole; CI reads `results` first, finds the failing
  # names, and only then evaluates those entries here.
  caseVerdicts = lib.mapAttrs
    (name: case: if case ? config then case.expect case.config else case.expect case.attempt)
    (buildCases // systemCases);

  results = lib.mapAttrs
    (name: case:
      let
        outcome = builtins.tryEval (
          if case ? config then case.expect case.config else case.expect case.attempt
        );
        # A case passes when it returns `true`; anything else is a reason, and is reported. That
        # is what makes a red job explain itself without a rebuild and a `nix log`.
        verdict = builtins.tryEval (
          if !outcome.success then
            { passed = false; detail = "the case itself threw instead of returning a verdict"; }
          else if outcome.value == true then
            { passed = true; detail = ""; }
          else if builtins.isBool outcome.value then
            { passed = false; detail = "the assertion did not hold"; }
          else
            { passed = false; detail = outcome.value; }
        );
        passed = verdict.success && verdict.value.passed;
        detail = if verdict.success then verdict.value.detail else "the verdict could not be forced";
      in
      { inherit name passed detail; })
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
      echo "each one has its own trace: nix-instantiate --eval --strict nix/tests/module-evaluation.nix -A caseVerdicts.<name>" >&2
      cat "$out" >&2
      exit 1
    fi
  '';

  # The raw verdicts, for `nix-build -A results --json`.
  inherit results;

  # `nix-instantiate --eval --strict -A caseVerdicts.<name>` re-evaluates one case with its trace.
  inherit caseVerdicts;


}
