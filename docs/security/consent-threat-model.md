# Consent layer threat model

This document is the threat model for the consent binding & approval model described in
RFC-013. It covers the consent layer as a separate security layer from Trust, Integrity and
Compatibility, and names the threats, mitigations and residual risks that apply to consent
specifically.

It is architectural documentation only. No production code changes, no new Cargo
dependencies, no CLI flags, no new crates.

## 1. Assets

| Asset | Why it matters | Where it lives |
| --- | --- | --- |
| Consent grant | Authorises a specific plan to proceed | In the actor's session; recorded in the operation ledger |
| Plan digest binding | The consent is only valid for this exact plan | Computed from `Plan`; stored alongside the consent record |
| Actor and scope | Who authorised it and for what profile | `Scope::User` / `Scope::System` from `nexa-state` |
| Consent expiry | Stale consent must not be reused | Wall-clock grant time + expiry, on the ledger record |
| Consent revocation | A withdrawn consent must stop future use | Revocation marker on the ledger record |
| Ledger integrity | Consent records are audit evidence | `state.sqlite3` via `nexa-state` (`StateStore`, `HistoryEntry`) |

## 2. Adversaries and assumptions

Assumed hostile or untrustworthy:

- **A compromised or coerced actor.** Someone with the actor's credentials can grant
  consent. Nexa cannot distinguish a willing actor from a coerced one; this is stated
  rather than mitigated.
- **A local attacker with the same privileges as the user.** Out of scope for protection,
  consistent with the overall threat model (T-local). Nexa does not escalate privileges to
  defend against it.
- **A machine-level attacker with root.** Out of scope; root can rewrite the ledger and
  everything Nexa checks.
- **A plan that changes between consent and execution.** The digest shown to the actor
  must match the digest executed; a mismatch is a consent violation.

Trusted:

- `nexa-state`'s SQLite ledger as the durable record of consent grants, denials, expiries
  and revocations.
- `PlanDigest` as the binding between a shown plan and an executed plan.
- The existing Trust, Integrity and Compatibility layers, which consent never bypasses.

## 3. Threats and mitigations

### C1 - Consent granted for one plan, another plan executed

*Threat.* An actor consents to plan A (install firefox 1.0 via apt), but plan B
(install firefox 2.0 via apt, or install via a different backend) is executed instead —
because the plan was swapped, regenerated, or mutated between consent and the backend call.

*Mitigation.* Consent is bound to `PlanDigest`, which covers every user-visible field of
`Plan`. The consent-binding step compares the digest of the plan to be executed against
the digest of the consented plan; a mismatch refuses execution. No consent is ever
transferable between plans.

### C2 - Consent reused beyond its scope

*Threat.* A user-scope consent is used to authorise a system-scope operation, or a consent
granted for one package/plan is reused for a different package/plan.

*Mitigation.* Consent carries an explicit actor and `Scope`. User-scope consent never
covers system profiles; system-scope consent is a separate, explicit decision. Scope
confusion is mitigated by the same `ProfileRef`/`Scope` checks already in `nexa-state` and
`nexa-exec`. Consent is keyed on plan digest, so it cannot be reused across packages,
versions, backends or actions.

### C3 - Stale consent replayed

*Threat.* A consent granted earlier (earlier invocation, earlier plan, expired window) is
replayed to authorise a new change.

*Mitigation.* Consent is time-bounded and non-persistent by default: it expires at the end
of the invocation unless a longer window is explicitly requested with an explicit expiry.
Expired consent is refused. Every non-dry-run change requires a fresh consent unless a
valid, unexpired, unrevoked consent exists for the same actor, scope and plan digest.

### C4 - Consent revoked but still honoured

*Threat.* An actor revokes consent, but the change proceeds anyway because the revocation
was not checked or not recorded.

*Mitigation.* Revocation is recorded on the operation ledger alongside the grant. The
consent-binding step checks revocation before authorising any backend call. A revoked
consent can never be re-used for the same plan digest, actor and scope.

### C5 - Consent granted without the actor seeing the plan

*Threat.* Consent is obtained for a plan the actor never reviewed — a blank or hidden
consent that authorises an unknown change.

*Mitigation.* Consent is only meaningful when bound to a plan that was displayed to the
actor (via `Plan::explain()`). The consent-binding step requires a plan digest computed
from the plan that was shown. No consent is granted for an unseen plan; the RFC does not
define a UI for obtaining consent, but any implementation must present the plan before
requesting consent.

### C6 - Consent bypasses Trust / Integrity / Compatibility

*Threat.* Consent is treated as a master key that overrides Trust policy, Integrity checks
or Compatibility requirements.

*Mitigation.* Consent is a separate layer that sits *after* Trust, Integrity and
Compatibility, never before. A consented plan that fails any of the other three layers is
refused before consent is even considered. Consent never overrides `TrustPolicy`, never
skips archive/digest verification, and never bypasses `Plan::single_backend()` or capability
requirements.

### C7 - Consent not recorded, so it cannot be audited

*Threat.* A change proceeds with consent, but there is no record of who consented, when,
for what plan, and on what terms — making the change unauditable.

*Mitigation.* Every consent grant, denial, expiry and revocation is written to the
`nexa-state` operation ledger as `OperationItem`/`HistoryEntry` entries, alongside the plan
digest, actor, scope, grant time, expiry and revocation marker. `nexa history --show` can
report consent state for each operation.

### C8 - Dry run mistaken for consented execution

*Threat.* A dry run (`Plan::dry_run = true`) is recorded as a consented change, or a
consented change is recorded as a dry run.

*Mitigation.* Dry runs require no consent and call no backend; they produce
`OutcomeStatus::Planned`. Consent is only required for non-dry-run backend calls. The two
are distinguished by `Plan::dry_run` and recorded separately on the ledger.

## 4. Residual risks

- **Coerced or credential-compromised actor.** Nexa cannot distinguish a willing actor from
  one acting under duress or with stolen credentials. Consent records the actor and scope
  but not the circumstances of the grant.
- **Ledger compromise.** If the SQLite ledger or the machine it lives on is compromised,
  consent records can be forged or erased. Nexa does not defend against a machine-level
  attacker; this is stated in the overall threat model (T-root).
- **Plan digest collisions.** `PlanDigest` is assumed collision-resistant for the fields it
  covers; if the digest algorithm is ever weakened, the binding between shown plan and
  executed plan weakens with it.
- **No UI defined.** This RFC does not define how consent is obtained (prompt, config,
  ceremony). A poor UI could obtain consent without meaningful review (C5); that is a later
  design decision, outside this threat model's scope.

## 5. Relationship to the overall threat model

This document extends `docs/security/threat-model.md` with consent-specific threats
(C1–C8). The overall threat model's assets (installed software, profile, trust roots, local
state database) and adversaries (network, compromised repository, crafted archives, local
attacker, root attacker) all apply unchanged to the consent layer. Consent does not change
any mitigation in the overall threat model, and the overall threat model's mitigations are
not weakened by consent.

---

*See also: `docs/rfcs/013-consent-binding-and-approval-model.md` (RFC-013),  
`docs/security/threat-model.md` (overall threat model), `DECISIONS.md` (binding decisions).*
