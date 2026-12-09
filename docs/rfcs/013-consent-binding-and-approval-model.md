# RFC-013: Consent Binding & Approval Model

**Status.** Proposed — not yet reviewed or accepted.  
**Scope.** Architectural documentation only. No production code changes, no new Cargo
dependencies, no CLI flags, no new crates. This RFC describes where consent belongs in
Nexa's security model, what it binds to, how it is scoped, and how it relates to Trust,
Integrity and Compatibility — as three separate layers.

## 1. Problem statement

`nexa-exec` turns a `Route` into a `Plan` — the change Nexa will ask a backend to make —
and then `execute` asks the backend before and after, concluding only from a transition.
Between the plan and the execution there is a gap: nothing in Stage C records *who asked
for this change, when, and on what terms*. The plan can be shown to the user, but there is
no model for an explicit, scoped, time-bound consent that binds a particular plan to a
particular actor before the backend is called, and no record of that binding after the
fact.

Stage D.0 adds consent as a separate security layer. It does not change `Plan`,
`PlanDigest`, `UnverifiedPlan`, `Confirm`, `execute`, Trust policy, Compatibility semantics,
or any CLI surface. Consent is not an execution preflight: it does not run the backend, it
does not auto-approve, and it adds no `--yes`/`--apply`/`--execute` flag.

## 2. Consent as a separate layer

Nexa already has three security layers:

| Layer | Decides | Lives in | What it protects |
| --- | --- | --- | --- |
| **Trust** | Whether a repository/package may be used at all | `nexa-security` (TUF, `TrustPolicy`, `RepositoryTrust`) | Provenance, signatures, expiry, unfree licences |
| **Integrity** | Whether the bytes are what was signed | `nexa-security` (archive inspection, digests) | Tampering, archive escape, zip-slip |
| **Compatibility** | Whether the change fits this machine | `nexa-router`, `nexa-resolver` (capabilities, variants, rejection rows) | Wrong backend, missing capability, unsupported distro |

Consent is a fourth layer, orthogonal to the other three:

| Layer | Decides | Guards the boundary between |
| --- | --- | --- |
| **Consent** | Whether this specific change may proceed *now* | The plan shown to the user and the backend call |

Trust answers *"may this package be installed?"*; Integrity answers *"are these bytes
genuine?"*; Compatibility answers *"can this backend perform it?"*; Consent answers *"has
the user authorised this exact plan, for this scope, right now?"*

A package can pass Trust, Integrity and Compatibility and still not be installed, because
consent has not been granted. Conversely, consent never bypasses the other three: a
consented plan that fails Trust, Integrity or Compatibility is refused before any consent
is even considered.

## 3. Design

### 3.1 Consent is bound to a plan digest, not to a package name

Consent binds to the exact plan that was shown — captured by `PlanDigest` — so that the
consent presented and the consent acted upon are provably the same plan. A plan digest
covers every field of `Plan` that a user could act on: changes, backends, capabilities,
privilege requirement, rejected variants, warnings, verification promise. Two plans that
differ in any of those fields have different digests; consent granted for one cannot be
reused for the other.

Consent does *not* bind to a package name alone. A consent for "install firefox" at
version 1.0 does not cover "install firefox" at version 2.0, nor a different backend, nor
an upgrade instead of an install. The binding is to the full plan.

### 3.2 Consent is scoped

A consent carries:

- **Actor** — who gave it (`Scope::User` or `Scope::System`, matching `nexa-state`'s
  `Scope`). User-scope consent covers the user's own profile; system-scope consent covers
  system profiles and requires an explicit, separate decision.
- **Plan digest** — the exact plan bound to this consent.
- **Granted at** — wall-clock time of grant.
- **Expires at** — after which the consent is stale and must be re-obtained. Defaults to
  the duration of the current invocation (a single plan → execute cycle) unless the actor
  requests a longer window.
- **Revocation** — a consent can be revoked before expiry; revocation is recorded in the
  ledger.

Consent is never transferable between actors: a user-scope consent does not authorise a
system-scope operation, and vice versa. Scope confusion is mitigated by the same
`ProfileRef`/`Scope` checks that already exist in `nexa-state` and `nexa-exec`.

### 3.3 Consent is recorded in the ledger

Every consent grant, denial, expiry and revocation is written to `nexa-state`'s operation
ledger (`HistoryEntry`/`OperationItem`), alongside the plan digest and the outcome. This
makes consent auditable: `nexa history --show` can report whether a change was consented,
by whom, and for what plan. A change that reaches the backend without a matching consent
is treated as a policy violation and recorded as such.

Consent records do not change any existing migration or ledger schema. They reuse the
existing `operation_items`/`HistoryEntry` vocabulary: the plan digest and consent fields
are carried as structured entries on the operation, consistent with how `backend`/`source`
were added in migration 5 and `ambiguous` in migration 6. No new migration is introduced
by this RFC.

### 3.4 Consent is time-bounded and non-persistent by default

A consent granted for an invocation expires when that invocation ends. There is no stored,
long-lived "always install this" consent. A longer window must be explicitly requested,
has an explicit expiry, and can be revoked. There is no automatic approval: every
non-dry-run change requires a fresh consent unless a valid, unexpired, matching consent
already exists for the same actor, scope and plan digest.

### 3.5 What consent does not do (deliberately out of scope)

This RFC does not define:

- A `ConsentProvider` or `ConsentVerifier` type.
- Approval tokens or a token issuance/verification protocol.
- Storage beyond the existing ledger vocabulary.
- New commands or CLI flags (no `--yes`, `--apply`, `--execute`).
- Authorization APIs beyond the plan-digest binding.
- Locks or journal migration beyond what already exists.
- Execution preflight that runs the backend before consent.
- Automatic approval of any kind.
- `nexa install|remove|upgrade` behaviour changes.

These are left to later RFCs, once this model is accepted.

## 4. Relationship to existing types

This RFC does not change any of the following. It describes how consent relates to them:

- **`Plan` / `PlannedChange` / `PlanAction`** (`nexa-exec/src/plan.rs`) — what consent is
  bound to, via `PlanDigest`.
- **`PlanDigest`** — the digest of a plan; consent is keyed on it.
- **`Confirm` / `PackagePresence` / `SystemLister`** (`nexa-exec/src/confirm.rs`) — what
  `execute` uses to confirm a change after the backend runs; consent precedes this, it does
  not replace it.
- **`execute` / `Outcome` / `OutcomeStatus`** (`nexa-exec/src/execute.rs`) — unchanged;
  `OutcomeStatus::Planned` already represents a dry run where nothing was asked of any
  backend.
- **`Scope` / `OperationKind` / `OperationStatus` / `HistoryEntry` / `OperationItem` /
  `StoredOperation` / `RepositoryTrust`** (`nexa-state/src/history.rs`, `store.rs`) — the
  ledger vocabulary consent records reuse.
- **`TrustPolicy`** — unchanged; consent never overrides trust.

## 5. Rejected alternatives

### (a) Consent as a field on `Plan`

Rejected. `Plan` is a description of a change; adding consent to it would mix the decision
("may this proceed?") with the description ("what will happen?"), and would make every plan
carry actor/scope/expiry fields it does not need. Consent is a separate object bound to a
plan digest, not a field of the plan itself.

### (b) Consent as part of Trust policy

Rejected. Trust decides provenance and policy; consent decides authorisation. Combining
them would let a trust policy silently authorise changes, and would make revocation a trust
store operation. They remain separate layers.

### (c) Automatic approval for dry runs / confirmed plans

Rejected. A dry run (`Plan::dry_run = true`) already requires no backend call and no
consent — it only prints the plan. A confirmed plan still needs consent before the backend
is called; confirmation happens after, not before.

### (d) `--yes` / `--apply` / `--execute` flags

Rejected per standing instructions. Consent is granted outside the CLI surface this RFC
defines; how a UI obtains consent (a prompt, a config flag, an operator ceremony) is a
later design decision and not part of this RFC.

## 6. Migration path

This RFC introduces no code and no migration. When a later stage implements consent:

1. Add a consent-binding step between plan display and `execute`, keyed on `PlanDigest`.
2. Record grants/denials/expiries/revocations as `OperationItem` entries on the operation
   ledger, reusing the existing vocabulary.
3. Refuse any non-dry-run backend call whose plan digest has no matching, unexpired,
   unrevoked consent for the actor and scope.
4. Surface consent state in `nexa history --show`.

None of these steps is part of this RFC.

## 7. Open questions

- Whether consent should be revocable per-plan or per-session, and how revocation is
  surfaced to the actor.
- Whether a longer-than-invocation consent window requires a named expiry or a named
  purpose (or both).
- How `nexa history --show` displays consent state without changing the stable JSON
  schema.

These are recorded here so they are not lost when implementation begins.

## 8. Decision

**Status: Proposed.** This RFC is not accepted until reviewed. Acceptance does not imply
implementation; implementation is a separate stage with its own decisions.

---

*See also: `docs/security/consent-threat-model.md` (threat model for this layer),  
`docs/security/threat-model.md` (overall threat model), `DECISIONS.md` (binding decisions).*
