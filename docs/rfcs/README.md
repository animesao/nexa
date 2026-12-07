# RFCs

Design records for changes that span more than one crate, change the manifest or repository
format, or alter a safety invariant. An RFC states the problem, the design, the rejected
alternatives and the migration path. Accepted RFCs are implemented in the code they describe;
`DECISIONS.md` records the resulting binding choices in one line each.

| RFC | Title | Status |
| --- | --- | --- |
| [001](001-layer-above-nix.md) | Nexa as a layer above Nix | accepted |
| [002](002-manifest-format.md) | The `package.toml` format | accepted |
| [003](003-repository-trust.md) | Signed static repositories | accepted |
| [004](004-transactions.md) | Build-then-apply transactions | accepted |
| [005](005-profiles-and-generations.md) | Profiles, generations and drift | accepted |
| [006](006-cli-surface.md) | CLI surface and command gating | accepted |
