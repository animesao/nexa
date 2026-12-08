# RFC-004 - Build-then-apply transactions

**Status:** accepted · implemented in `nexa-transaction`

## Problem

An install that fails halfway must never leave a profile that is missing software it used to
have, or containing two versions of the same application. Users must be able to see what will
happen before it happens, and see what did happen afterwards.

## Design

1. The resolver produces a `Plan` (ordered steps, serialisable, printable).
2. `--dry-run` records the plan and stops.
3. Every install/upgrade is realised first. Nothing touches the profile in this phase.
4. One backend `install` call adds all new paths; one `remove` call drops superseded and
   removed paths, including the old path of an upgraded package.
5. History is written before the first step (`plan_json`) and closed with a terminal status,
   including on failure, with the failing item marked `failed`.
6. A removal whose package is no longer installed makes the plan stale; it is refused rather
   than applied to a profile that changed since resolution.

## Rejected alternatives

- **Per-package apply.** Simple, but a failure at package *n* leaves *n-1* new and everything
  else old - the state Nexa promises never to produce.
- **Nix-style "build the whole profile closure in one derivation".** Powerful, but it makes the
  plan opaque and couples profile structure to Nix's evaluation (RFC-001).
- **Remove-then-add ordering.** Creates a window where the profile is missing packages the user
  still has.

## Consequences

Peak disk usage during an install is higher (all new paths exist before the switch), which is
the same trade-off every atomic package manager makes. History is the audit trail: every plan,
every item outcome, every failure.
