# RFC-001 - Nexa as a layer above Nix

**Status:** accepted · implemented in `nexa-backend`, `nexa-backend-nix`, `nexa-resolver`

## Problem

Linux has no shortage of package managers, and most new ones either wrap an existing manager
thinly (and inherit its model) or reimplement everything including content-addressed storage
(and take years to become trustworthy). Nexa needs to be genuinely independent in its concepts
while reusing the one part of the ecosystem that is expensive to get right: the Nix store, NAR
archives and binary caches.

## Design

Nexa owns the layers above the store:

- its own **package format** (`package.toml`) and its own **repositories**;
- its own **resolution** rules (channel, version, Nexa-level dependencies, conflicts);
- its own **transaction** semantics and **history**;
- its own **CLI** and, later, GUI.

Nix is reached exclusively through `PackageBackend`, implemented once by `nexa-backend-nix`
over documented CLIs (`nix build`, `nix profile`, `nix store`, `nix path-info`, `nix eval`,
`nix flake metadata`). The trait speaks Nexa's vocabulary, not Nix's: `BuildOutput`, not
`drvPath`; `StorePath` with validated invariants; `AppliedChange`, not a list of profile
symlink names.

## Constraints

1. Only documented CLI behaviour is parsed. No store database, no `.drv` internals, no
   `nix-instantiate` output without a documented `--json` form.
2. The supported Nix version is pinned (`MIN_NIX_VERSION`), and `--extra-experimental-features
   "nix-command flakes"` is passed on every call so behaviour does not depend on user config.
3. Every argument is a validated token; nothing is ever concatenated into a shell string.
4. A second backend must be possible without touching the resolver, transaction or CLI.

## Rejected alternatives

- **Thin `nix-env` wrapper.** Inherits Nix's model, offers nothing Nexa's format cannot do
  better, and cannot provide transactional history.
- **Full reimplementation of the store.** Multi-year effort, and the security properties of
  content-addressed storage are exactly where a new implementation is most likely to be wrong.
- **Using Nix's module system as the package format.** Binds the format to a language and to
  Nix internals, and makes validation a matter of evaluation rather than data.

## Consequences

- Features Nix does not expose via CLI are unavailable; this is a design limit, not a bug to
  work around with fragile parsing.
- The adapter is the only place that can break when Nix changes, and it is covered by tests
  against a scripted `nix`.
