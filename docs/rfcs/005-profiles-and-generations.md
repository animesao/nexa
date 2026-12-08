# RFC-005 - Profiles, generations and drift

**Status:** accepted · implemented in `nexa-profiles`, `nexa-state`

## Problem

Nexa must remember what it did without becoming the authority on what is installed, and must
handle the case where reality and its own records disagree.

## Design

- A **profile** is a backend object identified by a path and a scope (`User` or `System`).
- User profiles live under the state directory (`<state_dir>/profiles/<name>`); the system
  profile is `/nix/var/nix/profiles/nexa/system`, created by the NixOS module.
- Each mutation creates a **generation** whose number the backend assigns.
- `nexa-state` records operations and the generation before/after each one.
- **Reconciliation** compares the backend's generations with the recorded ones and produces a
  `DriftReport`. It reports; it never deletes. `nexa doctor` prints it.

## Rejected alternatives

- **State as the source of truth.** A manual `nix profile install`, a restored snapshot or a
  failed write makes the database wrong, and a wrong database is worse than none.
- **Trusting the database for `list`.** Fast, but it means `nexa list` can lie.
- **Deleting unrecorded history rows.** Destroys evidence and can never be undone.

## Consequences

`nexa doctor` has real work to do, and losing the state file costs history, not packages.
Profile names are validated so the path construction cannot be used for traversal.
