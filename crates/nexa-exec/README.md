# nexa-exec

Performs a routed change, and records only what the machine corroborates.

```
Route ──▶ Plan (printed, and refusable) ──▶ Backend ──▶ Confirmation ──▶ Ledger
```

## Why a separate crate

`nexa-transaction` executes a `nexa_resolver::Plan`: store paths, generations, a profile that can be
rolled back. An `apt install firefox-esr` has none of those, and expressing it as one would put a
lie in the ledger ("installed /nix/store/…" for a package in `/usr/lib/firefox-esr`). So this crate
has its own plan type, and the two paths never share one.

## The plan

`plan_for(&Route, dry_run) -> Plan` builds a value that is printable (`explain()`), serialisable
(`--json`) and refusable before anything runs. It carries the package id, the manifest's version, the
backend's identifier, the variant, the source, whether root is required, the rejections the router
made, and the verification promise.

`PlanError` refuses three things by name: `WrongKind` (a `nexa`/`nix`/`appimage` route, performed by
another part of Nexa), `MissingCapability`, and `NoIdentifier`. A plan spanning several backends is
refused by `Plan::single_backend`, because one transaction cannot be split across managers.

### Install plans from sources (Stage C)

A source candidate (from `nexa source search` / `nexa resolve`) becomes an install plan through
`nexa_exec::install_plan`. [`InstallPlanBuilder`](crate::install_plan::build::InstallPlanBuilder)
turns a resolver result into [`InstallPlanV1`](crate::install_plan::model::InstallPlanV1), a
read-only, serialisable snapshot that is digested with SHA-256 over canonical bytes.

The plan is **not** an installer: it holds no bytes to download, no command to run, and no consent.
It names exactly one backend (`InstallPlanBuilder` refuses multi-backend plans with a typed
`MultiBackend` error), re-applies the trust floor, and rejects any compatibility verdict that does
not permit installing — `Unknown` never becomes `Compatible`. A serialised plan is always untrusted
input and is validated by [`UnverifiedPlan::verify`](crate::install_plan::integrity::UnverifiedPlan),
which recomputes the digest and compares it with the stored one.

See [`docs/architecture/install-plan.md`](../../../docs/architecture/install-plan.md) for the data
model, canonical encoding, digest domain separation, integrity errors, and the Stage C guarantee→test
table.

## Confirmation: the part that matters

The manager's exit status is not evidence. `execute` asks the backend what it has **before** the
change and again **after**, and concludes from the transition:

| Before | Manager said | After | Conclusion |
| --- | --- | --- | --- |
| absent | success | present | `Confirmed` |
| absent | success | absent | `NotConfirmed` |
| present | success | present | `NotConfirmed` — nothing this run did |
| present | success | absent | `Confirmed` (removal) |
| absent | failure | present | `Ambiguous` |
| absent | failure | absent | `Failed` |
| any | any | unanswerable | `Ambiguous` |

Only `Confirmed` is success. `OutcomeStatus::operation_status` maps the rest to `Failed` or
`Ambiguous`, so a row is never written as `succeeded` on the strength of an exit code.

`SystemLister` is a one-method trait (`list_installed`) so the comparison runs against a scripted
backend in tests and against the real adapter in the field; any `SystemBackend` is a lister.

## The ledger

`record_outcome(&StateStore, &Plan, &Outcome)` writes one operation and one item per change, with
the backend and the source attached, and closes the row with the status the evidence supports.
`record_failure` writes the same shape for a plan that never reached a backend (no privilege, a
refused route). Both always close the row exactly once: an attempt nobody can read later is the
failure mode this crate exists to prevent.

## Tests

`tests/execution.rs` drives `execute` against a `FakeBackend` whose answer is a value, covering every
row of the table above, plus a dry run that never asks the manager to change anything, an install of
an already-present package, a plan handed to the wrong backend, and the ledger rows each conclusion
produces. Nothing here is run against a live distribution manager; that claim belongs to a job that
installs a package for real, and none exists yet.
