# nexa-transaction

Applies a resolved plan to a profile.

## What this crate owns

- **Ordering**: build everything, then switch the profile once per direction (adds, then
  removals). A build failure therefore cannot leave a half-installed profile.
- **Upgrades as replacement**: an upgraded package's new store path is added and the old one
  removed in the same transaction, so the profile does not grow.
- **Staleness detection**: a plan whose removals no longer match the profile is refused instead
  of being applied to a profile that changed since resolution.
- **History**: the plan is serialised into `operations.plan_json` before anything runs, every
  item is recorded with its own status, and the row is always closed with a terminal status -
  including on failure.
- **Dry runs**: resolution and history, no builds, no mutation.

## What it deliberately does not own

- Dependency resolution (that is `nexa-resolver`).
- Building and profile switching (that is a `nexa-backend` implementation).
- Storage of history (that is `nexa-state`).

## Types

| Type | Role |
| --- | --- |
| `Engine` | Runs one plan against one profile. |
| `Options` | `dry_run`, `keep_generations`. |
| `RecipeSource` | Supplies a `DerivationSpec` per package id; implemented for `LocalRegistry`. |
| `Execution` / `ItemOutcome` / `ItemStatus` | What actually happened, item by item. |

## Guarantees

1. No profile mutation before every install/upgrade has been realised.
2. A failing transaction is still recorded, with the failing item marked `failed`.
3. Absolute store paths only: every path the engine passes to a backend has been validated by
   `nexa_backend::StorePath`.
