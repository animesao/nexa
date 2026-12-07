# nexa-backend-nix

The only place in Nexa that knows what Nix is.

## Which Nix features are used

| Need | Documented interface |
|---|---|
| Version probe | `nix --version` |
| Evaluate an attribute | `nix eval --json --expr '<flake>#<attr>.<field>'` |
| Realise / substitute | `nix build --no-link --print-out-paths --json <flake>#<attr>` |
| Store facts | `nix path-info --json <path>` |
| Integrity | `nix store verify --recursive <paths>` |
| Cleanup | `nix store gc` |
| Profile mutation | `nix profile add/remove/list/history/rollback --profile <p> --json` |
| Pinned inputs | `nix flake metadata --json <flake>` |

All of these are stable, documented commands. The `nix-command`/`flakes` experimental
features are required; Nexa passes them explicitly (`--extra-experimental-features`) instead
of relying on user configuration, and refuses Nix versions below [`MIN_NIX_VERSION`].

Nothing reads the Nix database or store layout directly: integrity and metadata come from
`nix` itself, which keeps Nexa compatible across Nix releases.

## Testability

The adapter takes the `nix` executable path from configuration, so the test-suite drives it
with a scripted stand-in (`tests/fake_nix.rs`) that answers with recorded JSON. That exercises
argument construction, output parsing and error mapping for real. Tests that need a real Nix
installation are ignored unless `NEXA_TEST_REAL_NIX=1`.
