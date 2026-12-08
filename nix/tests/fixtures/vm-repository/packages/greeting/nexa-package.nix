# The package the VM test boots with.
#
# It lives in the source tree rather than in a `runCommand`, because the module resolves
# descriptors with `builtins.pathExists` at evaluation time: an unrealised derivation's output does
# not exist yet, so a store path here would fail before the machine ever booted.
{ pkgs }:
{
  package = pkgs.runCommand "nexa-test-package-1.0.0" { } ''
    mkdir -p $out/bin
    cat > $out/bin/nexa-greeting <<'INNER'
    #!/bin/sh
    echo "hello from a Nexa system package"
    INNER
    chmod +x $out/bin/nexa-greeting
  '';
  meta = {
    id = "greeting";
    version = "1.0.0";
  };
}
