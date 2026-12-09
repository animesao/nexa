# RFC-012 — Unified install transaction

**Status:** Proposed in full; **§21 (the resolver contract) Accepted**
**Date:** 2026-12-09
**Depends on:** RFC-004 (build-then-apply transactions), RFC-011 (cross-distribution)
**Decisions already in force and unchanged by this RFC:** D-041, D-042, D-043, D-047, D-048, D-049

> This RFC proposes, with one exception: **§21 is accepted** — the resolver's ranking order, the
> trust-floor/trust-ranking split, the removal of the `ValidateCompatibility` claim, the definition
> of `Verify`, and reporting sources as `configured`. Everything else still proposes. The RFC adds
> no D-050 or later to `DECISIONS.md` and implements no install, remove or upgrade path. Nothing here
> is a claim that the work is done.

---

## 1. Context

The 0.3 milestone added a source layer: `nexa-source` describes *where software comes from*
(Nixpkgs, the AUR, GitHub Releases, a Nexa catalogue), and four adapter crates implement it. What
does not exist is a path from a source candidate to an installed package. Today the two halves of
Nexa meet only through a manifest in a registry:

```text
nexa search/info/install ──▶ configured registry ──▶ manifest ──▶ nexa-router ──▶ nexa-exec ──▶ state
nexa source search/info  ──▶ source adapters ─────▶ candidates ──▶ (nothing)
```

`nexa install github:owner/repo` therefore does not exist, and `nexa source` cannot install
anything. That gap is deliberate — it is what `docs/sources/status.md` records as NOT IMPLEMENTED —
but it is the next thing worth building, and building it by extending the current install path
would produce a system that *looks* unified while quietly breaking the guarantees Nexa already
makes.

### What is already load-bearing

These are constraints, not suggestions. Each one is implemented and tested today.

| Constraint | Where | Consequence for this design |
|---|---|---|
| **A change is confirmed by re-asking the manager** (D-041). Only a transition counts; an exit code never does. | `nexa_exec::execute` | Every installer adapter must be *queryable*. A mechanism that cannot be asked "do you have it" cannot confirm, and must be reported as `ambiguous`. |
| **Ownership comes from the ledger** (D-042); `--take-over` is the only way past it. | `nexa_state::ownership` | A new install path must write ledger rows that the existing `Ownership` classifier can read, or `nexa remove` will refuse its own installs. |
| **A capability is claimed only when a code path reaches it** (D-043). Only `nix` claims `Rollback`. | `apps/nexa-cli/src/backends.rs` | The transaction layer must not invent rollback for native managers. |
| **`Capability` is not widened for sources** (D-047). | `nexa-source` | No new variant of `Capability` may be added to make this design easier. |
| **AUR is untrusted; a build cannot be planned as root** (D-048). | `nexa-source-aur` | Consent is per-candidate and the build runs unprivileged. |
| **A catalogue's trust comes from keys, not its name** (D-049). | `nexa-source-catalogue` | Consent level is derived, never declared by the source. |
| **A plan may span exactly one backend.** `Plan::single_backend()` returns an error otherwise. | `nexa_exec::plan` | See §4.3 — this is the finding that most changes the brief's picture. |
| **`synchronous = NORMAL` in WAL mode** | `nexa_state::store::configure` | A commit survives process death but not necessarily power loss. §6 states what this does and does not buy. |
| **The AppImage index is written tmp+rename with no `fsync`** | `nexa-backend-apps/src/appimage.rs` | Atomic against a crash in-process; not durable against power loss. Recorded as a gap in §16. |
| **No `nexa-build` crate exists.** | — | The brief names one; the tree has `nexa-backend`, `nexa-backend-nix` and `nexa-transaction`. This RFC uses the crates that exist. |

---

## 2. Problem statement

Nexa can install a package described by a Nexa manifest with strong guarantees (RFC-004): build
first, apply once, confirm by re-asking, record what happened. It cannot install a candidate that a
source produces, and the obvious way to add that — "let the install path also accept a candidate" —
loses three properties:

1. **Provenance.** Today a package's origin is a manifest digest inside a signed repository. A
   candidate's origin is a live query whose answer can change between planning and execution.
2. **Confirmation.** Today the confirmation question is "did this identifier appear in that
   backend's listing". For a portable artifact, there is no manager to ask — the definition of
   "installed" has to be written down.
3. **Ownership.** Today ownership means "a succeeded install recorded this identifier through this
   backend". An artifact install has to satisfy that rule with data the ledger can hold.

The design problem is therefore not "how do we add install". It is **how do we add install without
weakening the three guarantees the existing path has already proven.**

---

## 3. Goals

* One lifecycle from candidate to recorded install, for every source Nexa can name.
* A plan the user can read **before** anything happens, whose meaning is deterministic.
* Consent that is bound to substantial properties of that plan, and that a source cannot grant
  itself.
* Confirmation that keeps D-041's rule: a transition, observed, or the outcome is `ambiguous`.
* Ledger rows the existing `Ownership` classifier reads unchanged.
* Recovery that never invents success.
* An architecture where no source adapter holds an execution primitive.

## 4. Non-goals

* **Unified `remove` and `upgrade`** (Stages I in §19 — designed here only as far as the state
  machine requires).
* Automatic upgrade of everything; no background updating.
* Universal rollback. §8 states per-backend what is and is not reversible.
* Portable-app extraction (tar/zip). **It is unsafe until the hardening in §10.4 exists**, and this
  RFC treats it as a blocker rather than a detail.
* Any new cryptographic primitive; any change to NixOS integration (D-024) or the Nix module.
* Changing `Capability` (D-047) or existing public APIs without a stated reason in §18.

---

## 5. Proposed architecture

### 5.1 Layer diagram

```mermaid
flowchart TB
    subgraph SRC["nexa-source (exists)"]
        A1[Nixpkgs] ; A2[AUR] ; A3[GitHub] ; A4[Catalogue]
    end
    subgraph CORE["new: candidate + plan (nexa-exec extension)"]
        C[Candidate] --> V[Validator]
        V --> P[InstallPlan]
    end
    subgraph CONSENT["new: consent (nexa-exec)"]
        P --> K[ConsentToken]
    end
    subgraph TX["new: transaction (nexa-state extension)"]
        K --> T[Transaction] --> J[(Journal: same SQLite DB)]
    end
    subgraph INST["new: installer adapters"]
        I1[NixInstaller] ; I2[ManagerInstaller] ; I3[ArtifactInstaller]
    end
    T --> I1 & I2 & I3
    I1 & I2 & I3 --> VF[Verifier: Confirm per D-041]
    VF --> ST[State commit: operations + operation_items]
    ST --> OWN["nexa_state::ownership (unchanged classifier)"]

    A1 & A2 & A3 & A4 --> C
```

The dashed boundary that matters: **a source adapter appears only at the left edge.** It produces a
`Candidate` and nothing else. It never receives a `Runner`, never opens the ledger, and never
chooses an installer. Enforcement is structural, not disciplinary: `nexa-source`'s `Adapter` trait
has no method that takes a plan or returns a `Confirm`, so there is no shape for an adapter to
execute through. §10.5 lists the tests that keep it that way.

### 5.2 The lifecycle, and where the brief's sketch was wrong

The brief proposes a linear sixteen-step pipeline. Five changes are needed:

```mermaid
flowchart TB
    D[Discovery] --> C[Candidate]
    C --> X[Compatibility validation]
    X --> Y[Trust & integrity validation]
    Y --> SEL[Candidate selection]
    SEL --> PLAN[Install plan]
    PLAN --> CONSENT[User consent]
    CONSENT --> TXC[Transaction created]
    TXC --> LOCK[Resource locks held]
    LOCK --> PREP[Prepare / stage]
    PREP --> EXEC[Execute]
    EXEC --> VER[Post-install verification]
    VER --> COM[State commit]
    COM --> DONE[Completed]
    VER -.->|no transition observed| AMB[Partial / ambiguous]
    AMB -.-> REC[Recovery]
```

1. **Selection is not a separate stage after validation; it *is* validation, applied to many.** The
   resolver must validate each candidate to rank it (a candidate that cannot run here is not a
   fallback). Splitting "validate" from "select" produces a resolver that selects unvalidated
   candidates and a validator that runs too late.
2. **Locks are acquired before consent is *acted on*, not after the transaction exists.** The brief
   has "transaction created → resource locking". If the lock is taken after consent, the plan the
   user approved can be invalidated by another process between consent and execution. Consent must
   be given against a *locked* view (§5.3).
3. **Prepare/staging is mandatory for artifacts and Nix, and absent for managers.** For apt there is
   nothing to stage: apt fetches into its own cache. Requiring a staging step for every installer
   would mean writing a second download layer that does nothing.
4. **Verification cannot fail into "completed".** If the transition is not observed the outcome is
   `ambiguous`, and `ambiguous` is a terminal-for-humans state that still permits recovery — it is
   not a success with a note (D-041).
5. **Recovery is not a pipeline stage; it is a re-entry point.** A crash can happen at any stage, so
   recovery must be able to resume from *each* of created, prepared and executing. Modelling it as
   a step after the end would only handle the case that never needs it.

### 5.3 Ordering rule: lock → snapshot → plan → consent → execute

The precise ordering, which the rest of this document assumes:

```text
1. acquire transaction lock (advisory, on the state DB; see §6.5)
2. read the machine: what the backend/installer reports now      ← the "before" snapshot (D-041)
3. build the plan from (candidate, before-snapshot, policy)       ← deterministic input
4. compute plan digest; show it
5. consent bound to that digest
6. re-read the machine; if the snapshot changed, the plan is stale → back to 2
7. execute
8. verify (re-ask)
9. commit; release lock
```

Step 6 exists because consent is given by a human over seconds-to-minutes, and a package manager
running in another terminal can change the machine in that window. Re-reading and comparing is
cheap; assuming immutability is not.

---

## 6. Transaction state machine

### 6.1 States

The brief lists eighteen. Three are removed and two added. Rationale follows the table.

| State | Meaning | Persisted | Retry safe? | Crash here ⇒ |
|---|---|---|---|---|
| `created` | Journal row exists; nothing read yet. | id, operation kind, requested identifier | yes | discard; nothing happened |
| `locking` | Waiting for the transaction lock. | lock owner, waited-since | yes | lock expires; state is `interrupted` |
| `resolving` | Reading the machine and/or sources. | before-snapshot digest | yes | → `interrupted`, resume at `resolving` |
| `validated` | Plan built and digest bound; machine re-read matched. | `plan_json`, `plan_digest`, `before_snapshot` | yes | → `interrupted` |
| `awaiting_consent` | Waiting for a human. | `plan_digest`, `consent_required[]` | yes | → `cancelled` after timeout |
| `prepared` | Bytes staged / build artefacts materialised. No system change yet. | artifact digest, size, staging path | yes | delete staging, → `interrupted` |
| `executing` | The irreversible call is in flight. | `executing_step`, `started_at`, pre-step digest | **no** | → `interrupted` then `recovering` |
| `verifying` | Re-asking the mechanism (D-041). | expected transition | yes | → `recovering` |
| `committing` | Writing ledger + ownership rows. | outcome rows pending | **no** (idempotent by key) | → `recovering`, commit is retried |
| `completed` | Confirmed transition, committed. | terminal | — | stays `completed` |
| `failed` | Mechanism refused or errored before any change. | `error`, `stage` | yes (new attempt) | stays `failed` |
| `cancelled` | Human declined, or consent expired. | `cancelled_at` | yes | stays `cancelled` |
| `interrupted` | Process died; outcome **not** determined. | last known step | — | entry point for `recovering` |
| `recovering` | Determining whether the step happened. | probe results | yes | retried on next run |
| `partially_completed` | Some steps confirmed, some not. Terminal until a human acts. | per-step outcomes | — | call recovery explicitly |
| `needs_rollback` | A compensating action is feasible and recommended. | reason, feasible plan | — | call recovery explicitly |
| `rollback_in_progress` | Compensation running. | step | **no** | → `recovering` |
| `rollback_completed` | Compensation confirmed by the same rule. | evidence | — | terminal |
| `rollback_failed` | Compensation attempted and not confirmed. **Requires a human.** | evidence | — | terminal |

**Removed:** `rollback_required` (renamed `needs_rollback` — "required" implies Nexa can always
satisfy it, which §8 denies) and `rollback_in_progress`/`rollback_completed` were kept.
**Added:** `locking` (the lock is an observable state with a failure mode — a stale lock is exactly
the kind of thing a user needs to be told) and `partially_completed` was kept as terminal.

Note that `interrupted` and `failed` are **not** the same state, and collapsing them would be the
single most damaging simplification available here: `failed` means the mechanism said no and the
machine is unchanged; `interrupted` means nobody knows.

### 6.2 Transitions

```mermaid
stateDiagram-v2
    [*] --> created
    created --> locking
    locking --> resolving
    resolving --> validated
    resolving --> failed
    validated --> awaiting_consent
    validated --> resolving : snapshot changed
    awaiting_consent --> prepared : approved
    awaiting_consent --> cancelled : declined / expired
    prepared --> executing
    prepared --> failed : staging failed
    executing --> verifying
    executing --> interrupted : process died
    verifying --> committing : transition observed
    verifying --> partially_completed : no transition, no error
    verifying --> recovering : cannot ask
    committing --> completed
    committing --> recovering : commit interrupted (idempotent retry)
    interrupted --> recovering
    recovering --> committing : step did happen
    recovering --> failed : step did not happen
    recovering --> executing : step did not happen, may retry
    partially_completed --> needs_rollback : compensation feasible
    needs_rollback --> rollback_in_progress
    rollback_in_progress --> rollback_completed
    rollback_in_progress --> rollback_failed
    rollback_failed --> [*]
    rollback_completed --> [*]
    completed --> [*]
    failed --> [*]
    cancelled --> [*]
```

**Forbidden transitions, stated explicitly** (each has a test in §11):

* `executing → completed` — skips verification; this is the exact shortcut D-041 forbids.
* `interrupted → completed` — a crash is not a success.
* `recovering → completed` without a verification result — recovery may print `committing`, never
  `completed`.
* `awaiting_consent → executing` — a plan cannot execute without the prepared step for artifact and
  Nix installers, and cannot skip consent for any installer.
* `rollback_completed → completed` — undoing an install does not install it.
* `* → prepared` unless the previous state is `awaiting_consent` — staging before consent would mean
  fetching bytes the user has not agreed to fetch.

### 6.3 What is persisted per state

Only what recovery cannot re-derive. `before_snapshot` is stored as a digest plus the identifiers,
because the machine will be re-read and the digest is what proves the re-read is comparable.

### 6.4 Journal

The journal **is the existing SQLite store**, extended, not a parallel log file. Reasons:

* It already has WAL, `busy_timeout`, versioned migrations (0001–0007) and an integrity check.
* `operations`/`operation_items` are what ownership reads (D-042). A second store would need a
  synchronisation protocol between them, and any drift makes ownership lie.
* A separate append-only file would need its own fsync and rotation design for no gain.

Proposed additive migration `0008_transactions.sql`:

```sql
-- One row per transaction; `operations.id` stays the public identity so history and ownership
-- keep reading a single table. A transaction is a superset of an operation: every transaction
-- produces exactly one operation row.
CREATE TABLE transactions (
  operation    INTEGER PRIMARY KEY REFERENCES operations(id),
  state        TEXT NOT NULL,           -- §6.1 vocabulary
  step         TEXT,                    -- last entered step name
  plan_digest  TEXT,                    -- sha256 over the canonical plan (see 6.6)
  plan_json    TEXT,
  consent      TEXT,                    -- see §7.3
  consent_at   TEXT,
  executing_since TEXT,
  updated_at   TEXT NOT NULL
);
CREATE TABLE transaction_events (        -- append-only; the audit of the state machine
  id        INTEGER PRIMARY KEY,
  operation INTEGER NOT NULL REFERENCES operations(id),
  at        TEXT NOT NULL,
  from_state TEXT, to_state TEXT NOT NULL,
  detail    TEXT
);
```

Durability, stated precisely:

* `synchronous = NORMAL` in WAL means a committed transaction **survives process death** but a
  power loss can lose the last commit. That is the current setting and this RFC does not change it
  for ordinary operation, because the cost is a fsync per write on every state operation.
* The one place that must be stronger is the **transition into `executing`**. Losing that row means
  a crash leaves a step whose existence the journal does not record — the worst case, because
  recovery cannot then know to look. The proposal is a narrow `PRAGMA synchronous = FULL` around
  exactly that transition (one statement, one commit), not globally.
* `fsync` on the directory is irrelevant here because the SQLite file is not replaced; it is only
  relevant for the tmp+rename pattern (§16 gap).

### 6.5 Locking

One lock, on the state directory, acquired as an advisory `flock` on a lock file — **but**
`File::lock` is Rust 1.89 and the MSRV is 1.85 (this is exactly the constraint D-045 recorded). So:

* Stage E uses the existing pattern: a lock row in SQLite with an owner and a timestamp, and
  `busy_timeout` for short contention. This is what D-045 already chose for manager locks, for the
  same reason.
* When the MSRV rises, the row is replaced by a real `flock` probe and D-045's note applies to both.
* A lock older than a configurable horizon with no live transaction is reported as **stale, and
  requires an explicit `nexa transaction recover`** — never auto-broken, because auto-breaking is
  how two installs overlap.

### 6.6 Plan determinism

A plan is a function of `(candidate, before_snapshot, policy, nexa_version)`. The digest is
`sha256` over a canonical JSON encoding: sorted keys, no map iteration order, no timestamps, no
locale-dependent formatting, explicit units. Two runs with the same inputs must produce the same
digest; that property is a test (§11.2), not an aspiration.

`nexa_version` is in the input because a plan built by a different Nexa may execute differently, and
an old plan replayed under new code is how a "confirmed" dialog becomes a lie (§10.3).

---

## 7. The unified candidate and the plan

### 7.1 `Candidate` — already exists, extended additively

`nexa_source::Candidate` already carries id, version, summary, architecture, trust, artifact,
source id, channel and warnings. This RFC adds **only** what the plan needs and the source cannot
always supply, and marks each field's honesty explicitly:

| Field | Required? | Unknown means |
|---|---|---|
| `id: PackageIdentifier` | **required** | — |
| `version: String` | **required** (may be `""` for a package that has none) | — |
| `source_id`, `trust` | **required** | — |
| `artifact` (url, digest, size, format, arch, libc) | optional | the source installs through a manager instead |
| `license` | optional | **unknown**, never "free" |
| `dependencies` | optional | **unknown**, not "none" |
| `signature` | optional | **absence is a state**, and `TrustLevel` already encodes it |
| `distro_constraint` | optional | **any** — and this is a downgrade, so the plan must say so |

The rule that protects provenance: conversion from a source-specific type into `Candidate` **must
not default a field to a value that reads as assurance.** `license: None` prints "unknown", never
"public domain". A test asserts this for every field (§11.4).

#### Amended during Stage A: the fields live on a wrapper, not on `Candidate`

Stage A implemented this and found that extending `Candidate` in place would have changed all four
working adapters and every test that constructs one. The model is therefore a **wrapper**,
`nexa_source::UnifiedCandidate`, whose conversion (`from_source`) is total and copies provenance
verbatim. `Candidate` keeps its nine fields and its shape.

Two consequences worth recording here, because they refine this section:

* **`PackageType` is `Unknown` for a source with no mechanism.** `Flatpak` and `Snap` map to an empty
  type list rather than to a plausible-looking guess, so a candidate from them can be shown and
  cannot be ranked as installable.
* **`SourceCapability::ValidateCompatibility` is a false claim** and the resolver does not consult
  it. Compatibility is computed centrally from the candidate's metadata, which is the opposite of the
  per-adapter method the capability implies. See
  [`docs/architecture/unified-package-candidate.md`](../architecture/unified-package-candidate.md) §12.
  Removing the claim is a separate change to a shipped command's output.

#### Amended during Stage A: what "compatible" means for a manager-driven package

A Nix or AUR candidate states `architecture: "any"` and nothing else, because a derivation or a
recipe is architecture-neutral. If an unstated requirement counted as `Unknown`, every such candidate
would be refused and the resolver would be useless for its main case — which is what the first
implementation did.

The rule that §7.1 implies but did not state: **an unstated requirement is neutral, and "we confirmed
nothing" is `Unknown`.** Both halves are needed. "We confirmed something and contradicted nothing" is
`Compatible`; "we confirmed nothing" is not. For a manager-driven package that means compatible =
"the source stated no requirement this machine violates", which is deliberately weaker than "the
manager will succeed" - and is why the verdict is carried as a field rather than collapsed to a
boolean. Full rule and its tests: the architecture document, §4.

### 7.2 `InstallPlan`

New type in `nexa-exec`, deliberately separate from the existing `Plan` (which describes
manifest-driven changes). Sharing one type would force `Plan` to grow fields that are meaningless
for registry installs and vice versa.

Stage C builds a minimal, read-only [`InstallPlanV1`](crate::install_plan::model::InstallPlanV1).
The fuller draft below is the long-term target; fields marked **deferred** belong to later stages
(D consent, E journal, F adapters) and are **not** part of Stage C.

```rust
// Stage C (built): the fields below exist in InstallPlanV1.
// --- deferred (Stage D/E/F): transaction, before_snapshot, privileges, consent_required,
//    expected_after, changes, risks, rollback ---
pub struct InstallPlanV1 {
    pub plan_version: u64,                                    // schema domain
    pub name: String,                                         // identity
    pub version: String,                                      // identity
    pub package_type: PackageType,                            // identity + mechanism
    pub source_id: String,                                    // identity
    pub source_kind: SourceKind,                              // transport
    pub provenance_fingerprint: String,                       // origin
    pub compatibility: PlanCompatibility,                     // verdict + evidence
    pub trust_level: TrustLevel,                              // consent gate
    pub trust_basis: PlanTrustBasis,                          // floor result, informational
    pub backend_id: String,                                   // one mechanism only
    pub artifact: Option<PlanArtifact>,                       // expected digest + format
    pub intent: PlanIntent,                                   // user action + constraints
    // digest is computed over the canonical bytes, stored alongside the plan, never inside it
}
```

Determinism: every field is derived from the resolver result `(candidate, compatibility, machine,
policy, backend_id, intent)`. Unordered collections are ordered by their canonical bytes, never
collected from a `HashMap`.

**Deferred fields and their stage:**
- `transaction` / `before_snapshot` / `expected_after` / `changes` — transaction state (Stage E)
- `privileges` / `consent_required` — consent (Stage D)
- `risks` / `rollback` — per-installer outlook (Stage F; rollback is Nix-only, D-043)
- `consent_required` as a *binding* — Stage D; this stage records `consent_required` as
  informational data only (`PlanTrustBasis.consent_required`), never a granted consent.


### 7.3 Consent

`ConsentToken { plan_digest, reasons: Vec<ConsentReason>, granted_at, mechanism }` where mechanism
is `Interactive`, `--yes`, or `--dry-run`. Binding is to the **digest**; if any re-plan changes the
digest, every previously granted consent is void, which is the property the brief asks for and the
one that is easy to get wrong by binding consent to a package name.

| Situation | Required? | Recorded as |
|---|---|---|
| Nixpkgs install (official, signed) | no | `none` |
| native manager install | no | `none` |
| AUR build | **yes**, always (D-048) | `untrusted-source` + `build-from-recipe` |
| GitHub release artifact | **yes** | `unverified-publisher` |
| Nexa catalogue, `Community`+ | no | `none` |
| Nexa catalogue, `Unsigned`/`Untrusted` | **yes** (D-049) | `untrusted-source` |
| new repository | **yes**, and shows the derived trust level | `new-repository` |
| root required | **yes**, separate from the above | `privilege` |
| post-install script | **yes**, with the lines named | `install-script` |

`requires_consent()` on `TrustLevel` already decides the trust rows; this table adds the
non-trust reasons. **A source cannot add or remove a reason**: the reason list is computed by the
planner from the candidate and the policy, and the AUR adapter has no say in whether
`build-from-recipe` appears — which is why that decision lives in the planner and not in
`SourceDescriptor`.

`--yes` is not universal consent. It covers `none`-and-repeat situations only; `--yes` never covers
`privilege` (D-018's stance that Nexa does not escalate on its own) and never covers
`untrusted-source` — those need `--allow-untrusted`, separately, so that a shell history containing
`--yes` cannot silently become a policy.

---

## 8. Rollback and recovery, per installer

This section refuses the brief's implied universal rollback. It states, per installer, what is true
today.

| Installer | Reversible? | What "rollback" would actually mean | Evidence |
|---|---|---|---|
| **Nix** | **Yes**: generation switch | `nix-env --rollback` / profile generation change, then the same re-ask (D-041) | `Capability::Rollback` claimed by `nix` alone (D-043) |
| **Native manager** (apt/dnf/pacman/zypper/apk) | **No** as a rollback; **compensating action** only | Re-install the previous version if the manager still has it, which may itself fail (no cached package, dependency solved differently) | `Rollback` **not** claimed (D-043); `assert!(!apt.capabilities().has(Rollback))` |
| **Artifact** (AppImage / portable) | **Yes, by ownership**: the file is Nexa's | Delete the file and the registration; verify by re-listing the store | `nexa-backend-apps::Store::unregister` exists |
| **AUR build** | **Partly**: the built package can be removed by pacman, but the build directory and any dependency it pulled are the manager's business | Remove the installed package; the build tree is left or cleaned explicitly | — |

The distinction the brief asks for, stated plainly:

* **Rollback** restores the previous state and is *verified* by the same rule as an install.
* **Compensating action** undoes an effect without claiming the old state is restored.

Only Nix and the artifact store offer the first. Native managers offer the second, and the plan must
say so — `RollbackOutlook::Compensating { caveat }` rather than `Available`.

Recovery (§6.4) and rollback are different mechanisms and are not conflated: recovery determines
*what happened*; rollback *acts on* that determination.

---

## 9. Ownership and reconciliation

`Ownership` already has four states and a refusal rule (D-042). This RFC **adds no ownership state**;
it adds the data the existing classifier needs.

### 9.1 What is stored, and what is asked

| Question | Answered by | Not by |
|---|---|---|
| Did Nexa install this? | `operations` + `operation_items` (succeeded, non-dry-run, same backend) | installation time; file mtime |
| Does the machine still have it? | the backend/installer, asked now | the ledger |
| Which source did it come from? | `operation_items.source` (migration 5) plus the new `transaction.source_id` | guessing from the name |
| Is the source still the same? | re-querying it; a *changed* answer is reported, never silently accepted | caching the first answer forever |

### 9.2 Conflicts, and the rule for each

| Conflict | Rule |
|---|---|
| Package exists already | Plan reports `External` and refuses without `--take-over` (D-042, unchanged). |
| Different version present | Not an overwrite. The plan says "replaces X with Y"; consent names both. |
| Updated outside Nexa | Detected at the `before_snapshot` re-read; plan is stale, re-plan (§5.3 step 6). |
| Removed externally | `PreviouslyInstalledNowAbsent`; install proceeds, ledger gains a new operation rather than editing the old one. |
| Available from several sources | Resolver ranks by trust then priority; **the plan names the runner-up and why it lost** — no silent source switching. |
| Two installers claim one identifier | Refused. `Plan::single_backend()`'s rule generalises: one transaction, one installer. |
| Source disappeared / metadata changed | Reported as a distinct failure; **never** fall back to another source silently. |

### 9.3 Reconciliation

A `nexa verify`-style pass that compares ledger to machine for one package or all, producing the
existing `Ownership` values. It never *edits* history: a package that vanished becomes
`PreviouslyInstalledNowAbsent`, and a new operation records what was done about it.

---

## 10. Security model

### 10.1 Threats

| # | Threat | Damage | Defence | Residual risk |
|---|---|---|---|---|
| T1 | Source substitution (the id resolves to a different publisher later) | Install wrong software | `PackageIdentifier` is part of the plan digest; a changed answer is a new plan needing new consent | A source that legitimately changes hands |
| T2 | Package substitution (same name, different bytes) | Arbitrary code | digest check in `download`; mismatch refuses (§ `nexa_source::verify_bytes`) | Source with no digest ⇒ `verified: false`, needs `--allow-untrusted` |
| T3 | Dependency confusion | Pulling a public package where an internal one was meant | not solved by this RFC; the sources Nexa has do not carry shared namespaces. **Stated as open.** | unknown |
| T4 | Typosquatting | Wrong package | identifiers are source-qualified; `nexa plan` prints the exact source and URL | Human error remains |
| T5 | Catalogue key compromise | Signed malicious catalogue | TUF path in `nexa-security` decides authenticity; `TrustLevel` only decides consent. **They are separate and §16 gap G4 records that the adapter does not yet call TUF.** | Key compromise is detected only by TUF expiry/rotation |
| T6 | Checksum substitution (both digest and artifact replaced) | Install wrong software | digest must come from the same trust domain as the metadata (signed index), not from the artifact host | A source that supplies both from one unsigned place |
| T7 | Metadata corruption | Wrong plan | index validation already rejects; plan digest binds the result | — |
| T8 | Plan replay (old plan executed later) | Executing stale intent | plan digest includes `nexa_version` + `before_snapshot`; execution re-reads and compares (§5.3) | — |
| T9 | Downgrade | Reintroducing a vulnerable version | plan names both versions; a downgrade is a consent reason | Deliberate user choice |
| T10 | Path traversal in extraction | Write outside the target | **blocker**: no extraction is implemented; §10.4 states the required rules | — |
| T11 | Symlink attack | Write through a link | same as T10 | — |
| T12 | TOCTOU on staged bytes | Verify one file, install another | verify a file descriptor / hash after staging into a Nexa-owned dir with `0700`; the installed file is the verified one | — |
| T13 | Command injection | Arbitrary execution | argument vectors only (`Invocation`); no shell anywhere (`ProcessRunner` has no shell path) | — |
| T14 | Privilege escalation by an adapter | Root code from a source | adapters never hold a `Runner` that can elevate; `Privileges` is chosen by the planner; AUR build refuses root (D-048) | — |
| T15 | Concurrent transactions | Interleaved writes | single transaction lock (§6.5); stale lock needs explicit recovery | — |
| T16 | Journal corruption | Lost history | SQLite WAL + integrity check; `transaction_events` append-only | Power loss can lose the last commit (NORMAL) |
| T17 | Power loss during execute | Unknown state | `synchronous=FULL` on the `executing` transition; recovery probes | A crash *inside* the mechanism leaves `ambiguous` |
| T18 | Process death mid-install | Same | journal state + recovery, never auto-success | — |
| T19 | External manager changes state | Plan stale | re-read before execute (§5.3 step 6) | A change *during* execution cannot be prevented, only detected |

### 10.2 Rules that follow

* **No home-grown crypto.** Digests are `sha2`; signatures are the existing `nexa-signing`/TUF path.
* **A source cannot raise trust.** `TrustLevel` is derived (D-049) and the planner computes consent
  reasons; there is no setter an adapter can call.
* **Nothing escalates on its own.** `Privileges::Root` in a plan means the user is told, not that a
  sudo call is planned by the planner.

### 10.3 Replay, concretely

An old plan's digest cannot match a new execution because the digest covers `nexa_version` and the
`before_snapshot`. A journal row whose `plan_digest` does not equal the digest recomputed at
execution time is **refused**, not warned about.

### 10.4 Extraction — a stated blocker

Portable install from `.tar.gz`/`.zip` is **not** safe to implement until all of the following
exist, and this RFC treats them as prerequisites rather than implementation details:

1. Reject absolute paths and any `..` component after normalisation.
2. Reject symlinks and hardlinks that resolve outside the target root — resolve, do not string-match.
3. Apply a size cap (declared, from the catalog) and a file-count cap.
4. Extract into a `0700` directory Nexa owns, then verify digest, then move (T12).
5. Refuse setuid/setgid bits.
6. Never extract as root.

Until then, `ArtifactInstaller` supports **AppImage only**, which is a single file the existing
store already registers.

### 10.5 Tests that keep the boundary

* No adapter can obtain a `Runner` that elevates: type-level (no such constructor) and a test that
  greps the public API surface of `nexa-source*` for `Runner` in a signature that returns `()`.
* A fictitious adapter that *tries* to install cannot: the trait has no method to override.
* An artifact whose digest is wrong never reaches `prepared`.

---

## 11. Testing strategy

Every row names the *kind* of evidence, using the vocabulary the brief asks for.

| # | Area | Kind | What it proves |
|---|---|---|---|
| 1 | State machine transitions | unit | legal transitions succeed; forbidden ones are rejected by a total function |
| 2 | Transition totality/determinism | property (proptest-style, written without a new dependency if the workspace has none) | from any state and any event, exactly one successor or an explicit error; plan digest stable |
| 3 | Installer contract | contract | every installer implements `probe`/`execute`/`verify` and returns `ambiguous` rather than guessing |
| 4 | Identity & provenance | unit | conversion never defaults licence/deps to assurance |
| 5 | Trust & consent | unit + negative | AUR/GitHub/unsigned need consent; `--yes` does not cover privilege |
| 6 | Journal durability | scripted | kill after each transition; reopen; state is what was committed |
| 7 | Crash recovery | scripted fault injection | three outcomes: happened / did not / unknown |
| 8 | Idempotence | scripted | re-running `committing` does not duplicate rows |
| 9 | Concurrency | scripted (two processes) | second transaction waits or refuses; never interleaves |
| 10 | Ownership reconciliation | unit | the four `Ownership` values are produced from ledger+machine |
| 11 | Fake managers | **scripted — not live** | argv, confirmation, failure paths |
| 12 | Containers | **container-tested** | a real apt/dnf/pacman/nix where the matrix already runs |
| 13 | Negative/security | unit | traversal, symlink, digest mismatch, replay all refused |
| 14 | CLI compatibility | integration | `nexa search`, `source *`, `backend *` output unchanged |

Fault injection points, one per state: kill `-9` after `locking`, after `validated`, after
`prepared`, **inside** `executing` (the scripted manager sleeps then exits), after `verifying`
before `committing`. Only the last is allowed to end in `completed` without further work.

**Never call a fake test a real check.** The container matrix is the only place a real manager runs,
and the report must say which rows are mocked.

---

## 12. CLI design

```bash
nexa plan install nixpkgs:firefox          # print the plan; never installs
nexa plan install github:owner/repo --json # machine-readable, same digest
nexa install nixpkgs:firefox               # plan, consent if needed, execute
nexa install aur:yay --allow-untrusted     # AUR: consent + non-root build
nexa transaction list                      # in-flight and recent, with state
nexa transaction info <id>                 # plan, digest, events
nexa transaction recover <id>              # resume; never auto-success
nexa verify firefox                        # reconciliation
```

Compatibility, unchanged:

* `nexa search` → configured registry only (brief §"Не ломай", restated).
* `nexa source search|info|list` → external sources, unchanged.
* `nexa backend list` → manager capabilities, unchanged. `Capability` untouched (D-047).

Behaviour:

| Flag | Meaning |
|---|---|
| `--dry-run` | build and print the plan, record nothing, exit 0. Never a "preview" that secretly prepares. |
| `--yes` | answer the *repeatable* prompts; **not** `untrusted-source`, **not** `privilege`. |
| `--allow-untrusted` | the only way past a consent reason of that name; separate on purpose. |
| cancel (Ctrl-C / closed prompt) | → `cancelled`; if bytes were staged they are removed; nothing else changes. |
| permission denied | reported with what was needed and why; **not** escalated, not retried with sudo. |
| `--json` | every command; includes `state`, `digest`, `consent`, `rollback` outlook. |

`nexa install <plain-name>` keeps its current meaning (registry package) — `nixpkgs:firefox` is the
new spelling, and a bare name is **not** silently re-resolved as a source (that would be the silent
source switching the brief forbids).

---

## 13. Alternatives considered

### 13.1 One centralised executor (chosen, with a constraint)

`Transaction` orchestrates; `Installer` adapters are small and narrow.

* **Pro:** one place implements the state machine, locking and recovery — the three things that are
  easiest to get inconsistent.
* **Pro:** adding an installer touches one trait.
* **Con:** the central executor can accumulate mechanism-specific branches.
* Mitigation: the `Installer` trait is deliberately tiny (§14) and holds no policy.

### 13.2 Separate orchestration layer per execution driver (rejected)

* **Pro:** maximum isolation; each driver owns its journal semantics.
* **Con:** three state machines, three recovery implementations, three lock protocols. Recovery is
  the hardest part and the part most likely to be written once and copied badly.
* **Con:** ownership would have to read three journals to answer "did Nexa install this", and it is
  ownership that must never lie (D-042).
* Verdict: **rejected** — the correctness cost is in the multiplication, not in the abstraction.

### 13.3 "Sources install directly" (rejected outright)

The brief forbids it and it is also unsound: a source would need a `Runner` that can elevate, and
`nexa-source` would have to depend on `nexa-exec`, `nexa-state` and a lock. The current trait shape
makes it impossible, which is a feature.

### 13.4 A separate append-only journal file beside SQLite (rejected)

Two stores must be kept in step; a crash between them is exactly the case recovery exists for.
SQLite already provides atomicity; adding a second log adds a failure mode without adding a
guarantee (§6.4).

---

## 14. Component responsibilities

| Component | Owns | Must never |
|---|---|---|
| `nexa-source` (+ adapters) | discovery, metadata, download+verify | execute, decide consent, raise trust |
| Resolver (extension of `nexa-router`/`nexa-exec`) | ranking candidates, applying compatibility and policy | mutate state |
| Planner (`nexa-exec`) | building `InstallPlan`, digest, consent reasons, privileges | stage bytes, execute |
| Consent (`nexa-exec`) | binding a token to a digest | auto-grant |
| Transaction (`nexa-state` + `nexa-exec`) | state machine, journal, locking | declare success without verification |
| Installer adapters (new, small) | `probe`, `execute`, `verify` for one mechanism | choose policy, escalate, write the ledger |
| Ledger (`nexa-state`) | operations, items, ownership | infer ownership from anything but recorded ops |
| Recovery | determine what happened | assume success |

Installer trait, deliberately minimal:

```rust
#[async_trait]
pub trait Installer {
    fn kind(&self) -> InstallerKind;
    async fn probe(&self) -> Result<Probe, InstallerError>;   // the "before" reading (D-041)
    async fn execute(&self, plan: &InstallPlan) -> Result<Executed, InstallerError>;
    async fn verify(&self, expected: &str) -> Result<VerifyOutcome, InstallerError>;
}
```

No `rollback` method: §8 says only two installers can honestly offer one, and a method every
implementer stubs is the "capability claimed by existing" failure D-043 fixed. Rollback is modelled
as a *compensating plan* executed through the same state machine, which keeps one implementation of
confirmation.

---

## 15. Migration plan

Additive and staged; each stage leaves the tree green and ships nothing half-wired.

1. `0008_transactions.sql` — tables only, no readers. Old code unaffected (tests assert schema
   version).
2. `Transaction` type with the state machine as a **pure function** (state + event → next), tested
   without a database.
3. Journal writer for one operation kind (install), behind a flag never enabled in the CLI.
4. `InstallPlan` for **Nix only** — the one installer whose confirmation already exists.
5. CLI `nexa plan install` (read-only) — the first user-visible change, and it changes nothing.
6. `InstallPlan` for the artifact installer (AppImage only; extraction still blocked).
7. Manager installer, reusing `nexa-exec`'s existing confirm path rather than reimplementing it.
8. AUR, last, because it needs the build and the review is already there.

At every step `nexa install <name>` for a registry package behaves exactly as today.

---

## 16. Known gaps this RFC does not close

| # | Gap | Consequence |
|---|---|---|
| G1 | No `fsync` in the AppImage index write (`appimage.rs`, tmp+rename only) | Atomic vs. crash; **not** durable vs. power loss. Should be fixed independently of this RFC. |
| G2 | `synchronous = NORMAL` | Last commit can be lost on power loss; §6.4 argues `FULL` only around `executing`. |
| G3 | No real `flock` (MSRV 1.85) | Lock is a row, so a killed process leaves a row needing explicit recovery (§6.5). |
| G4 | Catalogue adapter does not call the TUF path | `TrustLevel` decides consent, not authenticity (`docs/sources/status.md`). |
| G5 | No extraction hardening (§10.4) | Portable install beyond AppImage is blocked. |
| G6 | No live source was ever contacted | Every claim about a real nix/makepkg/GitHub stays unproven (`REPORT-SOURCES.md`). |

## 17. Acceptance criteria

The RFC is satisfied when, and only when, all of these are true **and exercised by a test**:

1. From any state and event, the transition function returns exactly one successor or an explicit
   error — proven by a property test over the whole state space.
2. `executing → completed` and `interrupted → completed` are unrepresentable.
3. Two processes attempting one transaction: one proceeds, one waits or refuses; never interleaves.
4. A kill at each of the six injection points recovers to a state consistent with what the fake
   manager actually did.
5. A plan digest is identical across runs with identical inputs and differs when any of candidate
   version, source, digest, dependencies or `nexa_version` differ.
6. Consent granted for digest A does not permit executing digest B.
7. `--yes` does not cover `privilege` or `untrusted-source`.
8. An artifact with a wrong digest never reaches `prepared`.
9. Ownership: a package installed by the new path is `InstalledByNexa` and removable without
   `--take-over`; one installed externally stays `External`.
10. `nexa search`, `nexa source *` and `nexa backend list` output is unchanged (regression tests
    pass unmodified).
11. Native managers never report `Rollback`; only Nix offers `RollbackOutlook::Available`.
12. A stale plan (machine changed between consent and execute) is refused and re-plans.

## 18. Risks and open questions

* **R1 — Recovery is the whole risk.** Everything else is straightforward; determining "did it
  happen" for a mechanism that cannot be asked is the thing that will produce a wrong answer. The
  `ambiguous` state exists precisely so that the answer can be "unknown" — the temptation to guess
  will be constant.
* **R2 — `InstallPlan` vs `Plan`.** Two plan types is a real cost. Chosen because merging them gives
  registry installs fields they cannot populate truthfully.
* **R3 — One backend per transaction.** This RFC keeps `Plan::single_backend()`'s rule. A user
  installing from nixpkgs *and* apt in one command will be refused, as today. Whether that is
  desirable long-term is **open** — but relaxing it means a two-phase commit across two managers
  that have no such concept.
* **Q1** — Should `nexa install` with no source prefix ever consult sources, or stay registry-only?
  (Proposed: stay registry-only; adding a source is always explicit.)
* **Q2** — Is `partially_completed` terminal, or should a later recovery move it? (Proposed:
  terminal until an explicit command.)
* **Q3** — Where exactly does the `nexa_version` come from in a plan rebuilt after an upgrade —
  refuse, or re-plan? (Proposed: re-plan; never execute a plan built by other code.)

## 19. Implementation roadmap

No time estimates; dependencies and exit criteria only.

| Stage | Crates | Depends on | Exit criteria |
|---|---|---|---|
| **A** Candidate model | `nexa-source` | — | required/optional fields with explicit unknown semantics; provenance test |
| **B** Resolver + validation | `nexa-source` (not `nexa-router`/`nexa-exec`; see §5.1) | A | **met**: ranking is a documented total order with the trust floor as a pre-filter, every refusal typed, `ValidateCompatibility` no longer claimed — §21 |
| **C** Install plan | `nexa-exec` | B | digest determinism test; plan printable and serialisable |
| **D** Consent | `nexa-exec` | C | digest binding; `--yes` limits; negative tests |
| **E** Transaction journal | `nexa-state` | C | migration 0008; state machine pure; durability test |
| **F** Installer adapters | `nexa-exec` (+ existing backends) | E | contract tests; `ambiguous` never success |
| **G** State + ownership | `nexa-state` | F | ownership test for both paths; no new state |
| **H** Recovery | `nexa-state`, `nexa-exec` | E, F | six injection points |
| **I** Remove / upgrade | all of the above | H | **out of scope here** — inherits the state machine |
| **J** CLI + release | `nexa-cli` | D–H | compatibility tests; `--json` everywhere |

Nothing in stages A–H may be reported as working before its exit criteria have a passing test.

---

## 20. Open questions for review

1. §6.5: accept a lock row until MSRV ≥ 1.89, or raise MSRV now? (Proposed: keep 1.85, as D-045
   did.)
2. §6.4: `synchronous=FULL` only around `executing` — is a per-statement pragma acceptable, or
   global? (Proposed: narrow.)
3. §7.1: should `Candidate` grow a `dependencies` field now, when only the AUR can populate it
   meaningfully? (Proposed: yes, as optional, because the plan's risk section needs it.)
4. §12: is `nexa plan install` the right name, given `--dry-run` already exists? (Proposed: yes —
   `--dry-run` implies the install was attempted; `plan` says nothing happened.)

---

## 21. Stage B review and the accepted resolver contract

Written after auditing Stage A against its own claims, then reviewed and approved. Every statement
below was checked against the code, and every claim that has a test names the test that exercises it.
Findings are labelled **A** (a confirmed bug), **B** (a contract that was ambiguous and has now been
decided) and **C** (already correct).

**Status of this section:** the four questions it raised were decided, and the decisions are
recorded below as accepted. They are:
§21.1 the ranking order and the trust-floor distinction, §21.2 `ValidateCompatibility`,
§21.3 `Verify`, §21.4 `configured` versus `reachable`.

### 21.1 The eight ranking keys — **Accepted**

`Score::ORDER` is a total order over eight components, compared in that order. All eight are `Ord`,
all are computed from the candidate and the `Policy`, and none reads the clock, the environment or a
global. The `weight_*` functions are the only places a number is chosen.

| # | Key | What it compares | Source of the value | Missing value | Surprise preference |
|---|---|---|---|---|---|
| 1 | `source_preference` | 0 if the user named this source | `Policy::preferred_sources`, matched on provenance | absent → 1 | **yes, by design**: it beats trust among offerable candidates |
| 2 | `compatibility` | compatible 0, unknown 1, needs-validation 2 | `Compatibility::from_candidate` | unstated field → `Unknown` = 1, not 0 | a source that states less ranks worse; deliberate |
| 3 | `trust` | official 0 … untrusted 4 | `provenance.trust`, copied from the source | never absent: `TrustLevel` has no "unknown" | a source cannot raise its own level |
| 4 | `package_type` | manager 0, artifact 1, build 2, catalogue 3, unknown 4 | `PackageType::infer_type`, which reads the source kind and whether an artifact exists | unknown → 4 | a manager doing the install beats Nexa storing bytes |
| 5 | `source_priority` | the registry's configured priority | the `Registry` entry, passed in by the CLI | none configured → `u32::MAX` | a lower number wins; below trust, so it settles ties only |
| 6 | `version` | negated numeric components, so newer is `Less` | the version as stated | unparseable → `[0]`, so it ties and key 8 decides | **yes**: newer wins among equal trust, which is the point |
| 7 | `metadata_completeness` | negated count of known fields | `PackageMetadata::known_field_count()` | zero known → 0 | **yes**: a richer listing wins a tie. The one key that rewards saying more |
| 8 | `tie_break` | `fingerprint | install identity` | both computed from provenance and identity | never absent | none: it exists only to make the order total |

**The trust floor is not key 3.** The floor is `Policy::require_trust`, applied in the exclusion pass
of `rank()` — the same pass as compatibility and duplicate detection — so a candidate below it is
rejected with `ConsentRequired` and never reaches `score_of`. Key 3 orders candidates that already
passed the floor. That separation is what makes the next two statements both true:

* naming a source (key 1) puts its candidates first **even over a more trusted candidate**, because
  key 1 is compared before key 3 — so `--prefer aur` on Arch offers `aur:foo` (untrusted) above
  `nixpkgs:foo` (official);
* the floor cannot be argued with: a candidate below it is refused whatever the preference, because
  exclusion happens before scoring, so there is nothing left to prefer.

That is asserted from behaviour rather than from the key list, in two independent tests:

| Property | Test |
|---|---|
| preference beats higher trust among offerable candidates, and the baseline without it does not | `scenario_a_preference_outranks_higher_trust_among_offerable_candidates` |
| the floor rejects before ranking and preference cannot undo it | `scenario_b_the_trust_floor_rejects_before_ranking_and_preference_cannot_undo_it` |
| …the same, with a single candidate | `preference_cannot_offer_a_candidate_the_trust_floor_refuses` |
| preferring one source does not hide the others | `preference_reorders_but_does_not_exclude_the_other_sources` |
| trust is compared before version | `an_older_trusted_candidate_beats_a_newer_untrusted_one` |
| equal trust and equal version are separated by a stable rule | `equal_trust_and_equal_version_are_separated_by_a_stable_rule` |
| configured priority settles two otherwise equal candidates | `source_priority_breaks_a_tie_between_two_otherwise_equal_candidates` |

**A — key 8 was not total, and is now.** `tie_break` was `install_identity()`, i.e. `id@version`,
which two catalogues both serving `nexa:foo@1.0.0` produce identically. With a stable sort the input
order decided the winner, so reversing the input reversed the answer. Found by a test that failed on
CI (`48233712875`, `2 failed; 29 passed`) rather than by reading the code. Fixed by prefixing the
provenance fingerprint — the key duplicate detection already uses — so the sort and the duplicate
rule now agree about what one candidate is. `8c627ff` is the fix;
`the_tie_break_is_total_so_equal_candidates_have_one_order` ranks a colliding pair forwards and
backwards and requires the same answer. The older test of the same name asserted `foo == foo` and
passed while the bug was live, which is why it was replaced rather than trusted.

**Determinism beyond reverse and rotate.** Checked, not assumed:

* no `HashMap` or `HashSet` on any path that reaches a comparison — the duplicate `seen` map is a
  `BTreeMap`;
* every sort site was enumerated. All but one are `sort_by` on a total key; the single
  `sort_unstable` is in a test fixture (`nexa-source-nix/tests/nixpkgs.rs`), not a ranking path. The
  four adapter-internal sorts (AUR, Nix, catalogue, GitHub assets) each sort on a string or version
  field before the resolver sees anything;
* the CLI asks sources in `registry.entries()` order and converts in that order, so the input list
  is deterministic before ranking starts. This matters because the duplicate rule keeps the *first*
  of two identical candidates;
* optional metadata is `Option`, never a sentinel, so an absent field cannot compare equal to a
  present one.

**Accepted:** the key order above, and the floor/ranking split, are the resolver's contract. A
future change to either is an architecture change.

### 21.2 `ValidateCompatibility` — removed from every adapter — **Decided and implemented**

All four adapters advertised `SourceCapability::ValidateCompatibility`. The `Adapter` trait has no
method for it, no adapter implemented it, and the resolver never consulted it: compatibility is
computed centrally from the candidate's own metadata.

A decision was required, and the three options were: remove the claim, add an empty trait method, or
redefine the capability as "can state the fields compatibility needs". The empty method was rejected
outright — it would turn a false claim into a fake implementation and make the defect harder to see.
The claim was removed from all four adapters.

**What was removed:** the capability from the descriptor lists of `nexa-source-aur`,
`nexa-source-catalogue`, `nexa-source-github` and `nexa-source-nix`. Nothing else. The resolver's
compatibility evaluation is untouched, `UnifiedCandidate` and the compatibility model are untouched,
and no source-side check was substituted for the resolver's.

**What was deliberately kept:** the enum variant. Deleting it would change the public
`SourceCapability::ALL` list, break `serde` round-trips of a document written by an older build, and
force a breaking change in a crate other code links against — for no gain, since an unclaimed variant
is inert. It is now documented as reserved and inert.

**Public output change (migration note).**

| Surface | Before | After |
|---|---|---|
| `nexa source info` text | `validate_compatibility  says whether a candidate fits this machine` under `capabilities:` | absent from `capabilities:`; listed under `not supported:` |
| `nexa source info --json` `capabilities` | contained `"validate_compatibility"` | does not |
| `nexa source info --json` `unsupported` | did not contain it | does |
| `nexa source list --json` `capabilities` | contained it | does not |
| enum / deserialising an old document | works | still works — the variant is retained |

No field was renamed and no shape changed in this step, so a consumer that iterates the capability
list is unaffected beyond seeing one fewer entry. A consumer that *requires* the string is testing
for a capability that never existed.

**Tests.** Every adapter now asserts it does **not** claim it:
`it_does_not_claim_a_capability_it_has_no_method_for` in the test module of `nexa-source-aur`,
`nexa-source-catalogue` and `nexa-source-github`, and
`no_adapter_claims_a_capability_the_trait_has_no_method_for` in
`nexa-source-nix/tests/nixpkgs.rs`. The nix adapter's
`the_adapter_claims_only_what_it_implements` used to require the fake capability; it now asserts the
positive half only — that the capabilities it does claim are ones it implements — and asserts the two
unbacked ones are absent.

### 21.3 `Verify` — defined, still unimplemented, still unclaimed — **Decided**

`Verify` means **checking fetched bytes against an expected digest that came from a trusted source.**
The whole of it:

1. obtain an expected digest from a trusted source;
2. obtain the bytes;
3. compute the digest of the bytes independently;
4. compare the two;
5. refuse to pass the artifact on when they differ.

Five things are called "verified" and they are not interchangeable. The code supports two of them:

| Thing | Exists? | Where | What it proves |
|---|---|---|---|
| a checksum in the metadata | yes | `PackageMetadata.checksum` | what the **source said**; Nexa has not checked it |
| an expected digest handed to `download` | yes | `Downloaded::expected` | what the **caller asked for** |
| a comparison of arrived bytes against that digest | yes | `Downloaded::verified()`, `verify_bytes` | that they match, **or** that nothing could be checked |
| a signature check | **no** | — | nothing |
| a post-install check on the machine | **no** | — | nothing |

`verified()` is `false` when no digest was published — "no digest to check" is not "verified" —
asserted by `no_published_digest_is_not_verified`. `verify_bytes` returns an error on a mismatch, so
step 5 holds for the digest it is given.

**It is still not `SourceCapability::Verify`.** The expected digest in `download` comes from the
caller, not from a trust decision about the source, so the third row is a weaker guarantee than the
capability describes. No adapter claims `Verify` and this RFC does not claim one does. Implementing
it needs a per-source trust decision about where an expected digest comes from, which is install-path
work and out of scope here — no download pipeline was built.

### 21.4 `available()` means configured — **Decided and implemented**

Four questions were being answered by one field. They are now kept apart:

| Question | Answered by | Cost | Reported as |
|---|---|---|---|
| configured? | `Adapter::available()` | none | **`configured`** |
| permitted? | `enabled` plus `TrustLevel::requires_consent` | none | `requires_consent` |
| searchable? | the claimed capabilities | none | the capability list |
| reachable right now? | nothing until a command tries and fails | one request | `failed_sources` when it fails |

All four adapters answer `available()` from configuration alone and return `Ok(())`; the Nix one
honestly notes that a missing binary becomes `Unavailable` on first use. So the registry's `usable()`
means "registered and enabled", and the CLI now says so:

* `nexa source list` prints a `configured` column instead of `available`, and adds a line stating
  that it does not mean the source was reached;
* the JSON field is `configured`, not `available`;
* `nexa source info` prints `not configured: <reason>` rather than `unavailable: <reason>`.

**What was not done.** `Adapter::available()` was not renamed. It is public API across four crates
and renaming it would be a broad refactor for a word, so the method keeps its legacy name and its
documented meaning ("configured, no I/O"), and the CLI uses the accurate word. `resolve` still
searches every enabled source — reachability is discovered by asking, not by pre-checking — and no
network probe was added to `list` or `info`.

**Test.** `a_configured_source_is_reported_as_configured_and_never_as_reachable` proves the
distinction rather than asserting the word: it lists the sources (all `configured: true`, no
`available` field, and the text contains no "available"), then asks `source search` in the same
fixture and requires every source to have failed, so the configuration answer was true while nothing
was reachable.

### 21.5 Trust and provenance, re-audited with test evidence (C)

Seven guarantees, each with its implementation and the test that exercises it. Every test named here
was checked to exist and to assert the guarantee, not merely a method name.

| Guarantee | Implementation | Test |
|---|---|---|
| provenance is copied, never re-derived | `UnifiedCandidate::from_source` builds `Provenance` from the source's own fields | `conversion_preserves_the_identifier_exactly`, `provenance_records_the_source_and_its_kind`, `a_catalogue_candidate_records_which_catalogue_answered` |
| a candidate cannot impersonate another source | `validate_identity` | `a_candidate_whose_prefix_contradicts_its_source_is_refused`, `a_catalogue_id_that_disagrees_with_the_source_id_is_a_contradiction` |
| package type follows the mechanism, not the source's claim | `PackageType::infer_type` reads only the source kind and whether an artifact exists | `a_source_may_not_claim_a_package_type_it_cannot_produce`, `a_nix_package_is_never_typed_as_a_native_package` |
| unknown is not compatible | `Compatibility::from_candidate` | `an_unstated_requirement_is_neutral_not_disqualifying`, `zero_checks_is_unknown_rather_than_vacuously_compatible`, `an_unknown_architecture_is_not_assumed_compatible` |
| trust is never raised | `TrustLevel` copied in `from_source`, never recomputed | `trust_is_copied_and_never_raised_by_conversion`, `a_signature_is_recorded_without_raising_trust` (rewritten: starts at `Untrusted`, proves the level is unchanged, the consent requirement survives, and the default floor still refuses it) |
| two catalogues serving one identifier are not merged | `same_package`; the fingerprint includes `source_id` | `two_catalogues_serving_one_identifier_are_different_packages`, `provenance_fingerprints_distinguish_two_catalogues_serving_one_name` |
| a preference cannot bypass the trust floor | the floor is applied in the exclusion pass, before `score_of` | `preference_cannot_offer_a_candidate_the_trust_floor_refuses`, `scenario_b_the_trust_floor_rejects_before_ranking_and_preference_cannot_undo_it` |

Three names in the first draft of this table did not exist; they were replaced with real ones after
checking each against the source. That is why this is a mapping and not a list.

### 21.6 What Stage B added, in one place

| Item | Verdict | Where |
|---|---|---|
| ranking key order | accepted, unchanged | §21.1, `docs/architecture/unified-package-candidate.md` §7 |
| trust floor vs. trust ranking | documented and tested | §21.1, two scenario tests |
| key 8 totality | fixed | `8c627ff`, one test |
| `ValidateCompatibility` | claim removed from four adapters, variant kept inert | §21.2, four tests |
| `Verify` | defined precisely, still unclaimed and unimplemented | §21.3 |
| `available()` | reported as `configured` in the CLI, method name kept | §21.4, one test |

No InstallPlan, no plan digest, no consent binding, no installer, no journal migration, no download
pipeline, no CLI install flag, and no capability behaviour was added by Stage B.

### 21.7 A finding from writing the tests: github cannot be searched

Not a defect introduced by this stage, and not fixed by it, but worth recording because the tests
walked into it twice.

`nexa-source-github` claims `detect`, `info`, `resolve`, `download` — and **not** `search`, which is
honest: a GitHub release is found by naming a repository, not by searching. But `nexa resolve` only
asks sources that claim `search`, and it skips the rest **without a failure row**:

```rust
if !adapter.supports(SourceCapability::Search) { continue; }
```

So `nexa resolve foo --source github` returns an empty result and an empty `failed_sources` — which
is the one thing this command is documented not to do. "Nothing was asked" and "nothing matched"
look identical. The capability contract is correct; the CLI's silence is not.

Stage B recorded this for Stage C rather than fixing it, because it is a CLI-output defect on the
search path. **Stage B.1 fixed it** — see §21.9.

### 21.8 Verification run

`cargo` is **not** available in the environment these changes were made in, so nothing was compiled
locally and no local result is claimed. The CI results below (run `48244592783`) cover the Stage B
state of branch `arena/dbef1378-nexa` **before** Stage C was implemented. Stage C code
(`crates/nexa-exec/src/install_plan/`) has not yet been compiled or tested by CI.

| Job | Result | Scope |
|---|---|---|
| `rustfmt` | success | Stage B baseline only |
| `check-test-clippy` | success | Stage B baseline only |
| `msrv (1.85)` | success | Stage B baseline only |
| `aarch64 (build and test)` | success | Stage B baseline only |

Stage C remains pending CI verification: `cargo check`, `cargo test`, `cargo clippy -D warnings`,
`cargo test --doc`, `cargo doc --workspace --no-deps` (`RUSTDOCFLAGS=-D warnings`), and
`cargo build --release` all still need to pass against the install_plan module.

### 21.9 `resolve` accounts for every source it did not ask — **Fixed in Stage B.1**

Four outcomes were collapsed into two. They are now separate:

| Outcome | Reported as | Field |
|---|---|---|
| asked, answered, nothing matched | a search with no results | `accepted: []`, nothing else |
| asked, failed | a failure | `failed_sources` |
| **not asked: cannot search** | a skip, with the capability that is missing | `skipped_sources` |
| not selected by `--source` | absent from the report | — |

`skipped_sources` is a **new field**; every existing field keeps its name and meaning, so a consumer
that ignores it still works and a consumer that reads `failed_sources` does not start seeing skips in
it. Each row carries `source`, `reason` (`unsupported-capability`), `capability` (`search`, omitted
when it does not apply) and a `detail` sentence that is the same in the text and JSON forms.

**Exit code.** If no source was asked at all, the command fails with `EXIT_USER` and says why. That
only happens when the user was explicit — naming a source that cannot search, or naming only sources
that could not be asked — because with no `--source` Nixpkgs and the AUR are always askable. Naming
several sources where one cannot search is **not** a failure: the others' answers are kept and the
skip is reported beside them.

**Text output** gains a `skipped:` section, and the no-candidates line becomes `not searched: ...`
when the reason is a skip rather than an empty result. `chosen:` is replaced in that one case with a
sentence saying nothing was searched.

**Tests** (`apps/nexa-cli/tests/resolve.rs`), all offline: a source without search is skipped with a
reason; resolving only an unsupported source is not an empty success; a source that answered is in
neither list; a search error is `failed`, never `skipped`; one skip does not discard the others'
answers; the text and JSON forms carry the same sentence; and a source nobody selected is absent
rather than skipped. Reachability is produced by breaking the fixture's pinned `nix` binary — no
test in this file constructs a request to the AUR, Nixpkgs, GitHub or a catalogue.
