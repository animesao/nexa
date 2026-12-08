# A package descriptor in the shape `nexa publish` writes: a function of no arguments that
# evaluates to an attribute set with one `package` derivation.
#
# This fixture is a *directory in the tree*, not a derivation, on purpose: the module reads
# descriptors with `builtins.pathExists`, and a store path that has not been realised yet does not
# exist during evaluation. A source path is copied into the store by Nix itself, so the test
# evaluates the same code path a real repository takes.
{ pkgs }:
{
  package = pkgs.hello;
  meta = {
    id = "hello";
    version = "1.0.0";
  };
}
