# The unified package candidate

What a package *is*, in the terms Nexa needs in order to rank it, and what it still does not know.
This document explains the model that `nexa-source` implements for RFC-012's Stage A. It describes
what exists; where something is proposed rather than settled, it says so.

**Status: implemented, not yet installing.** `nexa resolve` ranks candidates and explains the
choice. It cannot install, remove or upgrade anything, and no flag on it reaches code that can.

---

## 1. Why there are two candidate types

`nexa_source::Candidate` already existed: nine flat fields that four working adapters fill. Adding a
typed package type, provenance and compatibility to it would have changed every adapter and every
test that constructs one, including the four crates that are finished and tested.

So `UnifiedCandidate` **wraps** it:

```text
SourcePackage            Candidate            UnifiedCandidate
(a source's own type) ─▶ 9 flat fields  ─▶   + package_type
                                             + provenance
                                             + compatibility
                                             + metadata (12 optional fields)
```

`UnifiedCandidate::from_source` is the only conversion. It is total, it never fails, and it never
guesses. Validation is a separate step, because "the source returned this" and "this is coherent"
are different facts and both are needed.

The cost is two types to learn. The benefit is that no adapter changed, `nexa source search` prints
exactly what it printed before, and the four adapter crates did not need to be re-tested against a
new model.

---

## 2. Provenance is identity, not decoration

`Provenance` is copied at conversion and is never merged, defaulted or inferred from a name:

| Field | Meaning |
|---|---|
| `source_id` | `nixpkgs`, `aur`, `github`, `nexa-official`, `apt` |
| `source_kind` | the `SourceKind`, which is a different vocabulary from a backend |
| `source_package_id` | the identifier **in the source's own vocabulary**: an AUR package base, a GitHub `owner/repo` |
| `catalogue_id` | which catalogue answered, when several serve one `nexa:` prefix |
| `metadata_origin` | `source-api`, `catalogue-index`, `local-recipe`, `unknown` |
| `artifact_origin` | the URL the bytes would come from, when there are bytes |
| `trust` | the level the source declared, copied and never recomputed here |

Two rules follow, and both are enforced by `validate_identity` rather than documented only:

1. **The identifier must belong to the source that produced it.** A `github:` identifier from the
   AUR adapter is refused, not relabelled. Otherwise an install would be recorded against a source
   that never saw the package.
2. **The package type must be one that source can produce** (`PackageType::for_source`). A
   `nixpkgs:` candidate typed `Native` is refused. Silently reinterpreting it is how "the Nix
   package was installed by apt" becomes a bug report.

`Provenance::fingerprint()` is what duplicate detection uses, so two catalogues serving `nexa:foo`
are two packages while one source answering twice is one.

---

## 3. Package type is a mechanism, not a vendor

`PackageType` is `Nix`, `Native`, `SourceBuild`, `Artifact`, `Catalogue` or `Unknown`. It names *how*
an install would proceed, not who publishes the package. `Native` does not mean Debian's package; it
means a manager the platform layer detected.

`Unknown` is a real answer and not a failure: a candidate of unknown type can be searched for and
shown, and it cannot be installed, because nothing knows the mechanism. `Flatpak` and `Snap` return
an empty type list from `PackageType::for_source` — there is no adapter for them in this build, and
inventing a mechanism here would be the "declared, not implemented" failure this milestone exists to
avoid.

---

## 4. Compatibility: four verdicts, and only one permits an install

The failure this design prevents is the one a boolean makes inevitable — treating "I do not know
whether this runs" as "this runs".

| Verdict | Means | Permits an install? | Overridable? |
|---|---|---|---|
| `Compatible` | every requirement the source stated is met | yes, subject to trust | n/a |
| `Incompatible` | a stated requirement is violated | **no** | **no** |
| `Unknown` | nothing was confirmed and nothing contradicted | **no** | yes, with an explicit flag |
| `NeedsValidation` | a requirement exists that this build cannot evaluate | **no** | yes, with an explicit flag |

### The combination rule, which is the part worth reviewing

`overall()` applies four rules in order:

1. any `Incompatible` check makes the whole verdict `Incompatible` — a violated requirement is never
   averaged away by requirements that passed;
2. otherwise any `NeedsValidation` check, or any unmodelled requirement, makes it `NeedsValidation`;
3. otherwise, **if no check actually passed**, it is `Unknown`;
4. otherwise it is `Compatible`.

### Why an unstated requirement is neutral, and why that is not a loophole

This was the one real design bug found by the tests, and it matters enough to record.

A Nix or AUR candidate states `architecture: "any"` and no libc, because a derivation or a recipe is
architecture-neutral. Counting "not stated" as "unknown" made every such candidate permanently
`Unknown`, and the default policy then refused all of them — the resolver was useless for its main
case. Nine tests failed on exactly that.

So an unstated requirement is **neutral**: it is not a requirement, so there is nothing to satisfy.
Rule 3 is what keeps the failure mode closed. The two rules together say:

* "we confirmed something, and contradicted nothing" → `Compatible`;
* "we confirmed nothing" → `Unknown`, which is a refusal.

`architecture: "any"` is a **claim** and counts as a confirmed check. `architecture: "unknown"` is
the absence of one and does not. Both directions have a test, because the distinction is the whole
mechanism and it is easy to collapse.

### What is never done

* Nothing is inferred from a file name.
* A requirement stated in a vocabulary Nexa has no comparer for goes into `unmodelled`, which forces
  at least `NeedsValidation`. A string Nexa does not understand is not a string Nexa may ignore.
* A glibc floor is only checked when the machine's glibc version was actually read. Otherwise the
  check is `NeedsValidation`, not a pass.
* A version string that cannot be parsed makes the comparison `false`, which leads to a refusal the
  user can see and argue with, rather than a `true` that would install the wrong thing.

---

## 5. Metadata: `None` means unknown

`PackageMetadata` has twelve optional fields. Nothing is defaulted to a value that reads as
assurance:

* `license: None` — nobody said. Not "public domain", not "MIT".
* `dependencies: None` — nobody said. **Not** "no dependencies".
* `download_size: None` — nobody said. Not zero.

`unknown_fields()` returns the list in a fixed order (not collected from a `HashMap`, so the output
does not depend on the hasher), which is what lets the CLI print "source stated no license,
homepage, dependencies" instead of leaving a blank cell that everyone reads as "none".

A `Signature` records that a signature *was offered* and whose it claims to be. It never raises the
trust level: whether a signature checks out is a question for a verification path that does not
exist for source metadata yet.

---

## 6. Validation: four stages, kept apart

| Stage | Question | A failure means | Blocks |
|---|---|---|---|
| `validate_identity` | is it internally coherent, is provenance honest? | an adapter bug | display **and** install |
| `validate_shape` | is it complete enough to act on? | the source did not say enough | install only |
| `Compatibility::evaluate` | does it run here? | a property of the machine | install |
| `validate_trust` | may it be installed without a flag? | a decision for the user | install |

They are separable because they fail for different reasons and are fixable by different people. The
`blocks_display` / `blocks_install` split is what lets `nexa resolve` *list* a candidate it would
refuse to install — which is the behaviour a user needs, and which makes "why not the AUR build?" a
question with an answer.

### Unknown is not invalid

A candidate missing a field is not thereby invalid. A search result with no licence is exactly what
a search result looks like. Missing metadata is recorded and reported; it fails a check only where an
install genuinely cannot proceed without it (an artifact type with no artifact, a malformed digest, a
version that is empty or contains control characters).

---

## 7. Ranking

The comparison key is a total order over eight documented components, applied in this order:

| # | Key | Lower is better because |
|---|---|---|
| 1 | `source_preference` | 0 = the user named this source |
| 2 | `compatibility` | 0 = compatible, 1 = unknown, 2 = needs validation |
| 3 | `trust` | 0 = official … 4 = untrusted |
| 4 | `package_type` | 0 = a manager does it, then artifact, then build, then catalogue |
| 5 | `source_priority` | the registry's configured priority |
| 6 | `version` | negated numeric components, so newer sorts first |
| 7 | `metadata_completeness` | more known fields wins, as a last resort |
| 8 | `tie_break` | `provenance fingerprint` then install identity, so the order is **total** |

**Trust is compared before version.** A newer package from a less-trusted source does not outrank an
older one from a trusted source. Asserted by `an_older_trusted_candidate_beats_a_newer_untrusted_one`,
because the failure looks like a feature.

**Source preference (key 1) is compared before trust (key 3), and source priority (key 5) after it.**
That asymmetry is deliberate and is not a ranking key at all in the first case:

> **The trust floor is a filter that runs before any scoring, not key 3.**
> Key 3 orders candidates that *already passed* the floor. The floor itself
> (`Policy::require_trust`) is applied in the exclusion pass in `rank()`, alongside the compatibility
> and duplicate checks, so a candidate below it is rejected with `ConsentRequired` and never reaches
> `score_of`. That is why a preference cannot bring it back: there is nothing left to prefer.
> `--allow-untrusted` lowers the floor; it does not touch the order.

So the two statements that look contradictory are both true, and separate:

* **Among candidates that passed the floor**, naming a source puts its candidates first *even when
  another candidate is more trusted* — because key 1 is compared before key 3. Naming `--prefer aur`
  on an Arch box deliberately offers `aur:foo` (untrusted) above `nixpkgs:foo` (official).
  `scenario_a_preference_outranks_higher_trust_among_offerable_candidates` proves this, and proves
  the baseline (without the preference the official one wins) so the test measures the preference.
* **A candidate below the floor is never offered**, whatever the preference.
  `scenario_b_the_trust_floor_rejects_before_ranking_and_preference_cannot_undo_it` and
  `preference_cannot_offer_a_candidate_the_trust_floor_refuses` prove it, asserting the rejection
  reason is `ConsentRequired` rather than a ranking outcome.

`source_priority` is compared *after* trust, so a configured priority cannot beat a trust
difference — it only settles candidates of equal trust. A user who wants a source to win on trust
must prefer it (key 1), not raise its priority.

**Determinism** means the input order cannot decide the winner. The tests rotate and reverse the
input and assert the output is identical. Key 8 is the fingerprint-prefixed identity, not the
identity alone: two catalogues can both serve `nexa:foo@1.0.0`, so an identity-only tie-break left
two otherwise-equal candidates to the input order. Every tie-break now ends in a source id, which
is also the key duplicate detection uses. A test ranks one such pair forwards and backwards and
requires the same answer. `version` uses its own parser rather than `semver`: a
source may state `128.0`, a pacman `1:2.3.4-1`, or a git describe string, and refusing to rank
anything unparseable would make the AUR unrankable. Two documented consequences: a pacman epoch
dominates (because it is read from `1:2` as `1`), and a prerelease suffix compares equal to its
release and falls through to the tie-break.

**This policy is accepted.** The key order, and the split between the trust *floor* (a filter) and
trust *ranking* (key 3), were reviewed and approved as the resolver's contract; RFC-012 §21.1 and
§21.6 record the review. Nothing in this stage can install, so the order still cannot change a
machine — but it is no longer provisional, and a future change to it is an architecture change, not
a tuning exercise.

---

## 8. Rejections: typed, and nothing is dropped silently

Thirteen variants, each a different thing for the user to do:

`wrong-architecture`, `incompatible-libc`, `incompatible-requirement`, `unsupported-distribution`,
`unsupported-package-type`, `unknown-compatibility`, `needs-validation`, `insufficient-trust`,
`consent-required`, `invalid-candidate`, `missing-metadata`, `duplicate-candidate`, `not-usable`.

`Rejection::is_actionable()` separates "a flag changes this" from "nothing changes this": a wrong
architecture is final; an untrusted source is not. The CLI prints `(final)` on the ones that cannot
be argued with.

The most specific reason wins. "Wrong architecture" and "needs glibc 2.39" are different sentences,
and collapsing them into "incompatible" loses the one fact the user needs.

---

## 9. Duplicates and confusion

The brief's distinction, expressed as data structures:

| Question | Answer | Code |
|---|---|---|
| same package? | same provenance fingerprint **and** same identity | `same_package` |
| same name, different sources? | different packages that may conflict | `potentially_conflicting` |
| one source, same identity twice? | a duplicate | keyed by `(fingerprint, identity)` |
| one identifier, two catalogues? | **different** packages | the fingerprint includes `source_id` |

A name is never enough to merge two candidates. `conflict_groups` reports names shared by more than
one accepted candidate so a user does not install two of them by accepting two search results; it
merges nothing.

Grouping uses the name **as the source spells it**, so a GitHub `owner/repo` and a package called
`firefox` do not form a group. Conflating a repository path with a package name would be exactly the
kind of guess this milestone refuses.

---

## 10. Where the source layer's responsibility ends

| Component | Owns | Must never |
|---|---|---|
| An adapter (`nexa-source-*`) | discovery, metadata, download and digest verification | execute an install, decide consent, raise trust |
| `UnifiedCandidate` | carrying what a source said, with unknowns intact | infer, default, or repair provenance |
| Validation | deciding what a candidate is missing | repairing it |
| The resolver | ranking and refusing, with reasons | mutate state, or install |

An adapter has no method that reaches an installer, and `SourceCapability::Install` is not claimed by
any of the four adapters. The resolver is a pure function over candidates: its result contains only
candidates, rejections and the machine it was given.

---

## 11. What is not implemented

Said plainly, because each of these is easy to assume from the presence of a type:

* **No install, remove, upgrade or transaction.** Stage A stops at ranking. `InstallPlan`, consent
  tokens, the journal and the state machine are RFC-012 Stages C–H.
* **No persistence.** Nothing here writes to the state store, the ledger or a profile.
* **No live validation of any source.** No real Nixpkgs, AUR, GitHub or catalogue was contacted in
  this milestone. The adapters are exercised against scripted fixtures, as before.
* **Compatibility is checked against the metadata a source supplies.** For a manager-driven package
  that is `any` and nothing else, so "compatible" there means "the source stated no requirement that
  this machine violates" — not that the manager will succeed. That distinction is why the verdict is
  a field and not a boolean.
* **`SourceCapability::ValidateCompatibility` is still claimed by all four adapters and backed by no
  method.** Compatibility is computed centrally, in `nexa_source::compatibility`, not per adapter.
  See §12.
* **The catalogue adapter does not consult TUF**, and GitHub metadata is parsed from API JSON whose
  real shapes are assumed rather than captured (unchanged from the previous milestone).

---

## 12. Resolved defect: a capability nothing implemented

All four adapters used to advertise `SourceCapability::ValidateCompatibility`. The `Adapter` trait
has no method for it, none of the four implemented it, and `nexa source info` printed it as
supported.

**Fixed.** The claim was removed from the descriptors of `nexa-source-aur`, `nexa-source-catalogue`,
`nexa-source-github` and `nexa-source-nix`. Compatibility is computed centrally, from the candidate's
own metadata, which is the opposite of per-adapter checking — so no method was added to replace it.
Each adapter has a test asserting it does not claim either capability that has no method behind it.

The enum variant is deliberately kept. Deleting it would break deserialising a document written by an
older build and change the public `SourceCapability::ALL` list, for no benefit: an unclaimed variant
is inert. It is documented as reserved.

**Migration:** `nexa source info` and `--json` no longer list `validate_compatibility` as supported;
it now appears under `not supported:`. Full table in RFC-012 §21.2.

`SourceCapability::Verify` is defined but unimplemented and unclaimed — see RFC-012 §21.3. Digest
checking in `download` is a different, weaker guarantee and is not this capability.

---

## 13. Limits worth knowing

* `PackageMetadata` has no field for a package's own ABI, and `CompatibilityField::Other` exists as an
  escape hatch that is currently only populated by a source putting a string in `unmodelled`.
* A version key drops everything after the first non-numeric component, so `1.0.0-rc1` and `1.0.0`
  compare equal and the tie-break decides. Documented, tested, and a limitation rather than a bug.
* `MachineContext` is built from `nexa_platform`'s detection. A test supplies its own, so the resolver
  can be checked against a machine that is not the one running the test — which is necessary, since
  CI runs on both x86_64 and aarch64.
