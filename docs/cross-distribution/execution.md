# Execution: from a route to a recorded outcome

This document describes the path `nexa install`, `nexa upgrade` and `nexa remove` take when the
package is one a distribution manager, Flatpak or Snap can provide. It documents the code as it is
in `nexa-router`, `nexa-exec` and `apps/nexa-cli/src/native.rs`; nothing here is a plan.

## The pipeline

```text
manifest ──▶ Router ──▶ Route ──▶ plan_for ──▶ Plan ──▶ print ──▶ privilege ──▶ execute ──▶ ledger
```

Each arrow is a value a caller can inspect, print or refuse. There is no step that decides
something and then throws the reason away.

1. **Manifest.** `LocalRegistry::manifest_v2` reads the file, checks the bytes against the digest
   recorded in the channel index, and validates the document twice: the package rules (which are
   written against schema 1 and therefore apply to every document that has a `[build]`), then the
   variant rules. A schema-1 package gains its implicit `nexa` variant here, so the router never
   branches on the schema.
2. **Route.** `nexa_router::Router::route` turns the manifest's variants into candidates, applies
   the selector's documented rule order against what the machine reported, and returns a `Route`
   carrying the chosen variant, the backend, the identifier, whether root is needed, every
   rejection it considered, and every warning.
3. **Plan.** `nexa_exec::plan_for` converts the route into a `Plan`: one `PlannedChange` with the
   package id, the version, the backend's identifier, the variant, the source and the command
   description, plus what will be verified afterwards.
4. **Print.** The same `Plan` is printed as text or as JSON (`--json`). A `--dry-run` stops here.
5. **Privilege.** A plan that needs root is refused when the process is neither root nor in a
   group that may manage packages. The refusal names `sudo`/`doas` when one exists. Nexa never
   escalates on its own, and a refusal is recorded in the ledger as a failed operation.
6. **Execute.** `nexa_exec::execute` asks the backend what it has (once, before the change), asks
   the manager to change it, then asks again and decides what happened.
7. **Record.** `nexa_exec::record_outcome` writes one operation row and one item row per change,
   with the backend and the source attached, and closes the row with the status the evidence
   supports.

`nexa` never falls back: a package with no usable variant is an error that lists the rejections, and
a `nexa`/`nix`/`appimage` route is refused by `plan_for` with a sentence saying which part of Nexa
performs it instead.

## What counts as done

The manager's exit status is not evidence. After a change, Nexa re-asks the backend what it has and
compares the answer with what it saw *before* the change. Only a transition is a confirmation:

| Before | Manager said | After | Conclusion | Ledger |
| --- | --- | --- | --- | --- |
| absent | success | present | `Confirmed` | item `installed`, operation `succeeded` |
| absent | success | absent | `NotConfirmed` | item `ambiguous`, operation `ambiguous` |
| absent | failure | present | `Ambiguous` | item `ambiguous`, operation `ambiguous` |
| absent | failure | absent | `Failed` | item `failed`, operation `failed` |
| present | success | present | `NotConfirmed` (nothing this run did) | item `ambiguous` |
| present | success | absent | `Confirmed` (for a removal) | item `removed` |
| any | any | unanswerable | `Ambiguous` | item `ambiguous` |

`Confirmed` is the only status that records ownership: `install_records()` filters on
`kind = 'install' AND status = 'succeeded' AND dry_run = 0 AND action = 'install' AND
status = 'installed' AND backend IS NOT NULL`.

An `Ambiguous` or `NotConfirmed` outcome makes the command exit with code 1. A ledger row exists
either way, with a note saying the backend did not confirm and pointing at `nexa verify`.

## Ownership and `--take-over`

`nexa remove` asks two questions before it takes anything away: what the backend lists, and what
the ledger says Nexa installed through *that* backend under *that* identifier.

| Listing | Ledger | Verdict | Removal |
| --- | --- | --- | --- |
| yes | yes | `installed-by-nexa` | allowed |
| yes | no | `external` | refused, `--take-over` needed |
| no | yes | `previously-installed-now-absent` | refused: there is nothing to remove |
| unanswerable | — | `unknown` | refused, `--take-over` needed |

The verdict is written to the ledger when the removal is refused, so `nexa history` shows the
attempt and the reason rather than a gap.

## What `nexa list` shows

`nexa list` answers "what does Nexa manage here", from two sources: the Nix profile (asked directly,
because it is the truth about itself) and the ledger (succeeded native installs, minus confirmed
removals). Each row names the backend that owns it, because a row that does not say which manager
installed a package cannot be acted on.

A package a manager installed outside Nexa is deliberately **not** listed. That is the difference
between what Nexa manages and what is on the machine; the second question belongs to the manager's
own tools and to `nexa backend info`.

## What happens to an interrupted operation

Every command starts by closing any operation a killed process left `running`. That used to mean
`recovered` with an apology, which is a guess: the manager may have finished, or never started. For a
**native** install or removal the backend can still be asked, so it is — once per backend, before the
command runs — and the row is closed with the answer:

| Ledger item | Listing after the interruption | Closed as |
|---|---|---|
| install | present | `succeeded`, note says it was confirmed afterwards |
| install | absent | `failed`; nothing enters the ledger |
| remove | absent | `succeeded` |
| remove | present | `failed` |
| backend could not be asked | — | `recovered`, with the reason: "cannot tell" is an answer |

Items that disagree close the operation `ambiguous`, never as a partial success. The comparison uses
the identifier recorded in the plan (the ledger holds the Nexa id, the listing the manager's name) and
the same exact-matching rule `execute` confirms with. Nix operations are still left to `nexa verify`.

## What `nexa info` says

`nexa info` reads the manifest through the schema-2 view — the same reader the router and `install`
use — and answers the next question after "what is this package": **where would `nexa install` send
it**. The `route` field is the router's own answer for `Operation::Install` on this machine
(`backend (variant, identifier) via kind`), so the description and the behaviour cannot drift. A
package that would be refused says so in the refusal's own sentence rather than failing the
command: an unroutable package is a fact worth reading in `info`.

`flake` and `attribute` are optional in the JSON because a package that installs through a manager
has no `[build]` recipe at all.

## Flags

| Flag | Where | Meaning |
| --- | --- | --- |
| `--backend <name>` | `install`, `upgrade`, `remove` | Restrict the route to one backend. A package that cannot be installed that way is refused; it is not quietly installed another way. |
| `--variant <name>` | `install`, `upgrade`, `remove` | Restrict the route to one manifest variant, by name. |
| `--dry-run` | all three | Print the plan, ask for nothing, record a dry run. |
| `--take-over` | `remove` | Remove a package Nexa did not install (or cannot classify). |

## Why a second reader exists

`LocalRegistry::manifest` answers a schema-1 question and returns a `Manifest`, which cannot carry
`[[variants]]`. `LocalRegistry::manifest_v2` returns a `ManifestV2`. Both go through the same
private `verified_text`: one digest check, one traversal check, two readers. A document whose only
variants are `native`, `flatpak` or `snap` has no schema-1 spelling at all, so without the second
reader the whole path would be unreachable for exactly the packages it exists for.

## Not covered

- No live apt/dnf/pacman install is exercised by the test suite. The eight-distribution container
  matrix is read-only (D-040), and the native path is tested end to end against a fake `flatpak`
  that keeps its own installed list. The table in `platform-support.md` says the same thing.
- A single command cannot span several backends. A plan with more than one backend is refused by
  `Plan::single_backend`, and only one package is routed per command on this path.
