# Nexa — package execution and backend routing: work report

Branch `arena/dbef1378-nexa`. This report covers the work that closed the largest gap recorded in
`REPORT.md` §5: the native backends existed, were tested, and were exposed through `nexa backend`,
but **no CLI command called the selector**, so a user could not install a package through their
distribution's manager.

There is no Rust toolchain in the development sandbox, so **CI is the only authority for every
claim below.** `CI` (fmt, check, test, clippy with `-D warnings`) and `Platforms` are green on the
final commit of this work; the run ids are named where a claim depends on them.

---

## 1. What was asked

Perform the routed change: `nexa install` and `nexa remove` must go through the backend the selector
chooses, print a plan before doing anything, never claim a change the backend did not confirm, and
record what happened — including the parts that did not work — in a ledger that can answer "who
installed this?" later.

The standing constraints, unchanged: no status may be claimed without a test that exercised the
real thing; nothing configures a repository or escalates privilege on the user's behalf; a routing
failure is structural and named, never a silent fall back to Nix; documentation describes the code
as it is.

## 2. What was built

| Crate | State | What it is |
| --- | --- | --- |
| `nexa-router` (new) | complete, tested | `Router::{new, from_parts, route, decide, route_pinned, alternatives}`; `Route` carries backend, identifier, capabilities, privilege, every rejection with a reason, and warnings. `Operation::{Install, Remove, Upgrade, Inspect}`; `Strictness::{Free, Restricted, Only}`. |
| `nexa-exec` (new) | complete, 19 tests | `plan_for` → `Plan` (printable, serialisable, with `explain()` and `single_backend()`); `execute` (asks the backend before and after, concludes from the transition); `record_outcome` / `record_failure`; `OutcomeStatus::{Confirmed, NotConfirmed, Ambiguous, Failed, Planned}`. |
| `nexa-state` (extended) | migrations 5 and 6, tests | `operation_items` gained `backend` and `source`; both status vocabularies admit `ambiguous`; `Ownership::{InstalledByNexa, External, PreviouslyInstalledNowAbsent, Unknown}`, `classify` and `classify_one`. |
| `nexa-repository` (extended) | 3 new tests | `manifest_v2`, sharing one digest-verified reader with `manifest`. |
| `nexa-cli` (extended) | 14 new end-to-end tests | `native.rs`: route → plan → print → privilege → execute → record, for install, upgrade and remove; `--backend`, `--variant`, `--take-over`; `history --show` reports `backend`, `source`, `dry_run`; `list` reports native installs; `info` reports the routed backend. |
| `nexa-backend-native` (corrected) | capability table + tests | `rollback` withdrawn from dnf and zypper: no code path could drive one (D-043). |
| `nexa-backend-apps` (fixed) | exec retry | `ETXTBSY` is retried instead of being reported as a broken tool. |

## 3. The rule the work is built around

The manager's exit status is not evidence. A change is confirmed only by a *transition* observed by
asking the backend before and after it:

| Before | Manager said | After | Conclusion |
| --- | --- | --- | --- |
| absent | success | present | `Confirmed` |
| absent | success | absent | `NotConfirmed` |
| present | success | present | `NotConfirmed` — nothing this run did |
| present | success | absent | `Confirmed` (removal) |
| absent | failure | present | `Ambiguous` |
| absent | failure | absent | `Failed` |
| any | any | unanswerable | `Ambiguous` |

Only `Confirmed` is recorded as success. Everything else is recorded — an operation row, an item row,
and a note saying the backend did not confirm — and the command exits 1. The two failure modes the
brief names are both covered by tests: the manager that exits zero and installs nothing
(`an_install_the_backend_did_not_make_appear_is_not_a_success`, and the CLI's
`a_manager_that_exits_zero_and_installs_nothing_is_not_recorded_as_success`), and the manager that
exits non-zero and did do the work (`a_manager_that_failed_but_did_the_work_is_ambiguous_not_success`).

## 4. Ownership

`nexa remove` refuses to remove a package Nexa did not install, and says why. The verdict is
computed from the backend's listing and the ledger's *succeeded, non-dry-run* install records, with
`--take-over` as the single, explicit way past the refusal. The identifier problem is handled
honestly: the ledger is keyed by the package id the user typed and the listing by the manager's own
name, so `classify_one` takes the listing's answer as a boolean rather than pretending the two
vocabularies are comparable. Four tests pin the four verdicts, and the CLI tests pin that a package
installed by the user with `flatpak` is refused and recorded as refused.

## 5. Evidence

- `cargo test -p nexa-exec` — 19 execution tests, scripted backends only, no real manager.
- `cargo test -p nexa-state` — including `an_ambiguous_outcome_survives_the_round_trip`, which also
  pins that an ambiguous row does not establish ownership.
- `cargo test -p nexa-repository` — including `a_native_only_manifest_reads_as_v2_and_not_as_schema_1`
  and `a_tampered_native_manifest_is_still_refused`.
- `cargo test -p nexa-cli --test native` — 9 end-to-end tests through the real binary against a real
  registry on disk and a fake `flatpak` that keeps its own installed list: install confirmed,
  install not confirmed, dry run, remove an owned package, refuse then `--take-over`,
  second install of an already-present package, a Nix-only package still going to the profile, a
  `--backend` flag on a Nix-only package being refused, and a backend flag naming a manager this
  machine does not have.
- `cargo test -p nexa-cli --test native` also covers `nexa list` showing a native install with its
  backend and dropping it after a confirmed removal, an upgrade recorded as an upgrade, `nexa
  info` naming the backend `install` would route to, and an interrupted native install settled as
  `succeeded` or `failed` by asking the backend rather than guessed as `recovered`.
- A bug found while adding that last one: `info` parsed manifests with the schema-1 reader, so it
  failed outright on every package that has only managed variants. It now uses the schema-2 reader.
- `Platforms` — the eight-distribution read-only matrix and the apt output-parsing job, all green:
  no manager claims `rollback` any more (D-043).

## 6. What is still not covered

1. **No live install through apt, dnf, pacman, zypper, apk, xbps or portage.** The matrix is
   read-only by design (D-040), so the statuses in `platform-support.md` do not change: apt is
   `Supported` for detection and discovery, the rest are `Partial`. The native execution path itself
   is exercised against a fake manager that behaves like one, not against the real thing.
2. **No live Flatpak or snapd.** The fake `flatpak` is a script; it proves the pipeline, the argv and
   the confirmation logic, not Flatpak's behaviour.
3. **One package per command** on the native path, and one backend per plan (`single_backend`).
4. **A schema-2 manifest with no `[build]` gets fewer package-level validator rules** than one with
   a build recipe, because those rules are written against the schema-1 type. This is a gap in the
   validator, named in the code and not papered over.
5. Pre-existing gaps recorded in `REPORT.md` are unchanged: release packaging, multi-repository
   resolution, delegated targets, aarch64, and a real `nixos-rebuild switch` inside the VM test.

## Verdict

**ROUTED EXECUTION WORKS FOR A MANAGED PACKAGE; THE LIVE-MANAGER CLAIM IS STILL OPEN.**

`nexa install`, `nexa upgrade` and `nexa remove` now route a package to the manager that owns it,
print the plan first, refuse without privilege instead of escalating, confirm the result by asking
the backend before and after, and record what the machine corroborated — including refusal and
ambiguity. A package with only a `[build]` recipe keeps going to the transaction engine, so nothing
that worked before changed behaviour for a Nix package.

The claim that is *not* earned is "Nexa installs packages through apt/dnf/pacman/zypper/apk/xbps/
portage on a real machine". No CI job performs one, and calling it supported would be exactly the
kind of claim this project refuses.
