# A descriptor as a plain attribute set, with no function around it. The module accepts this too,
# so a hand-written repository does not have to be wrapped in a lambda.
{
  package = {
    outPath = "/nix/store/00000000000000000000000000000000-plain";
  };
  meta = {
    id = "plain";
    version = "1.0.0";
  };
}
