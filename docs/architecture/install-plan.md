# Install plan architecture (Stage C)

This document describes the install-plan layer in `nexa-exec`, introduced in Stage C of the unified
install transaction (RFC-012). It is **read-only**: it builds, digests, serialises and validates a
plan. It does not install, download, extract, execute, or record anything.

## Scope decision

Stage C builds on Stage B (the deterministic resolver in `nexa-source`) and produces a typed,
serialisable, digest-verified snapshot of one resolution result. Stages that come later are
**not** part of this document:

| Stage | What it adds | Status |
|---|---|---|
| D | Consent binding to a plan digest; `--yes` limits | not started |
| E | Transaction journal (migration 0008) | not started |
| F | Installer adapters; execution contract | not started |

Nothing here may be reported as working before its exit criteria have a passing test (RFC-012
§19). The Stage C exit criteria are: a digest determinism test, and a plan that is printable and
serialisable. Both are covered by [`crates/nexa-exec/src/install_plan/tests.rs`] (groups A–E).

## Data model

The plan is [`InstallPlanV1`](crate::install_plan::model::InstallPlanV1), built only through
[`InstallPlanBuilder`](crate::install_plan::build::InstallPlanBuilder). Every field is public and
immutable once built.

For each field, the four Stage C questions are answered below. "Must change the digest?" means a
change to the field must produce a different plan digest.

| Field | Needed for identity? | Affects action? | Can change before execution? | Must change the digest? |
|---|---|---|---|---|
| `plan_version` | no | no | no | yes — different schema = different digest domain |
| `name` | yes | yes | no | yes |
| `version` | yes | yes | no | yes |
| `package_type` | yes | yes (mechanism) | no | yes |
| `source_id` | yes | yes | no | yes |
| `source_kind` | yes | yes (transport) | no | yes |
| `provenance_fingerprint` | yes | no | no | yes — same source/catalogue/id = same origin |
| `compatibility.verdict` | no | yes (gate) | yes (re-evaluated) | yes |
| `compatibility.permits_install` | no | yes (derived) | yes | yes — derived from verdict |
| `compatibility.unmet_fields` | no | no (evidence) | yes | yes — evidence of *why* |
| `compatibility.unmodelled` | no | no (evidence) | yes | yes — constraints Nexa cannot model |
| `trust_level` | no | yes (consent gate) | yes (policy may change) | yes — part of what was decided |
| `trust_basis.metadata_origin` | no | no (evidence) | no | yes — where the trust came from |
| `trust_basis.trust_floor_met` | no | yes (derived) | yes | yes — derived |
| `trust_basis.consent_required` | no | yes (informational) | yes | yes — derived |
| `backend_id` | no | yes (which mechanism) | no | yes |
| `artifact.format` | yes | yes | no | yes |
| `artifact.digest` | yes | yes | no | yes — expected artifact fingerprint |
| `artifact.digest_algorithm` | no | yes | no | yes |
| `artifact.size` | no | no | no | yes |
| `intent.action` | no | yes | no | yes |
| `intent.version_constraint` | yes | yes | no | yes |
| `intent.source_constraint` | yes | yes | no | yes |

### What the plan deliberately does NOT contain

- No bytes to download, no command to run, no secret, token or environment variable.
- No unneeded absolute paths.
- Nothing that changes trust.
- No self-confirmed consent (`approved`, `consented`, `trusted`, `safe` do not exist as fields).
- No claim of installability — [`Verdict::permits_install`] on the compatibility verdict is the
  installability signal, and nothing in this type upgrades `Unknown` to `Compatible`.
- No `rollback` field (rollback is a Nix-only concern, D-043; native managers get compensating
  actions, not rollback).

## Builder and boundary checks

[`InstallPlanBuilder::build`](crate::install_plan::build::InstallPlanBuilder::build) is the only
public way to construct a plan. It delegates to
[`InstallPlanV1::from_resolver`](crate::install_plan::model::InstallPlanV1::from_resolver), which
re-checks every invariant at the plan boundary so the floor cannot be bypassed by calling the
builder directly:

1. **Compatibility gate** — the verdict is re-evaluated against the machine. If it does not permit
   installing (`Unknown`, `Incompatible`, `NeedsValidation`), the plan is rejected with
   [`PlanError::NotInstallable`](crate::install_plan::integrity::PlanError::NotInstallable).
   `Unknown` never becomes `Compatible`.
2. **Trust floor** — the candidate's trust level must be `>=` [`Policy::trust_floor()`].
   The floor is independent of ranking and cannot be bypassed here.
   Rejection: [`PlanError::BelowTrustFloor`](crate::install_plan::integrity::PlanError::BelowTrustFloor).
3. **Mechanism** — the package type must have an install mechanism (`Unknown` is rejected).
   Rejection: [`PlanError::NoMechanism`](crate::install_plan::integrity::PlanError::NoMechanism).
4. **Artifact digest** — if an artifact exists it must carry a digest to plan against.
   Rejection: [`PlanError::NoArtifactDigest`](crate::install_plan::integrity::PlanError::NoArtifactDigest).

The builder is deterministic: identical input yields an identical plan and digest. The digest is
computed over the canonical bytes as part of building.

## Canonical serialization

The digest's every promise is a property of the encoder, so `install_plan/canonical.rs` is a
hand-written canonical JSON encoder rather than a `#[derive(Serialize)]`.

| Property | How it is guaranteed |
|---|---|
| Fixed field order | Fields are appended in one function, in the documented order |
| `None` differs from absent | `None` writes `null`; there is no "omit the key" constructor |
| Empty differs from absent | An empty list writes `[]` |
| No formatting dependence | One encoder, no whitespace whatsoever |
| No floats | The value type has no float constructors |
| Deterministic collection ordering | Unordered collections are sorted by their canonical bytes |
| Digest excluded from digested data | The `digest` field is stored alongside the plan, never inside the hashed bytes |

The value type is closed: strings, unsigned integers, lists, objects, and explicit `null`. There is
no way to represent a float, a map (which would reintroduce key-ordering questions), or pre-rendered
bytes.

## Plan digest

A plan digest is a SHA-256 digest over the canonical bytes of an `InstallPlanV1`. SHA-256 is used
because [`nexa-security`] already depends on `sha2`; no new cryptographic dependency is introduced.

### Algorithm

`[`PlanDigest`](crate::install_plan::digest::PlanDigest)` wraps
`[`nexa_security::hash::Digest`](nexa_security::hash::Digest)` and is computed with
`[`PlanDigest::compute`](crate::install_plan::digest::PlanDigest::compute)` over canonical bytes.
It is serialised as a `sha256:<hex>` string so it is human-readable and domain-separated from the
raw byte array the security crate's `Digest` would otherwise serialise as.

### Domain separation (documented explicitly)

A plan digest is **not**:

- an **artifact digest** — that is `nexa_source::Artifact.sha256`, the fingerprint of the downloaded bytes;
- a **checksum** — that is an integrity check on transferred bytes;
- a **signature** — that is cryptographic authentication of origin;
- **consent** — that is a user's decision, deferred to Stage D.

It answers exactly one question: "do these canonical bytes, produced by this Nexa version, match the
digest stored with them?" A matching digest says nothing about safety, trustworthiness, or consent.

### Encoding and hashed content

The digest covers the canonical encoding, which:

- includes the format version (`plan_version`), so a future plan is never misread as this schema;
- explicitly excludes the `digest` field itself (a digest cannot cover its own bytes);
- is independent of JSON pretty-printing (same canonical bytes ⇒ same digest).

Typed rejection of an unknown version happens without panic (`PlanError::UnsupportedPlanVersion`).
No float fields exist, and nothing is ever hashed through `Debug`.

## Integrity validation

A serialised plan is **always untrusted input**: it may have been written by a different Nexa
version, edited by hand, or truncated in transit.

`[`UnverifiedPlan::verify`](crate::install_plan::integrity::UnverifiedPlan::verify)` decodes,
validates structure, recomputes the digest over the canonical bytes, and compares it with the
stored digest. Every outcome is typed — callers match on the variant, never on message text, and no
variant is reachable through `unwrap()` or a panic on user JSON:

| Error | Means |
|---|---|
| [`InvalidPlan`](crate::install_plan::integrity::PlanError::InvalidPlan) | not valid JSON / not a usable plan |
| [`UnsupportedPlanVersion`](crate::install_plan::integrity::PlanError::UnsupportedPlanVersion) | unknown schema version |
| [`InvalidCanonicalData`](crate::install_plan::integrity::PlanError::InvalidCanonicalData) | well-formed but violates the canonical shape |
| [`MissingPlanDigest`](crate::install_plan::integrity::PlanError::MissingPlanDigest) | no digest stored |
| [`UnsupportedDigestAlgorithm`](crate::install_plan::integrity::PlanError::UnsupportedDigestAlgorithm) | algorithm this build does not hash with |
| [`PlanDigestMismatch`](crate::install_plan::integrity::PlanError::PlanDigestMismatch) | recomputed digest differs from stored |
| [`PlanInvalidInvariant`](crate::install_plan::integrity::PlanError::PlanInvalidInvariant) | structural invariant the digest alone cannot prove |

Builder-side rejections (`NotInstallable`, `BelowTrustFloor`, `NoMechanism`, `NoArtifactDigest`,
`MultiBackend`) live on the same typed surface so the plan boundary is one error domain.

## Staleness now vs later

Integrity ≠ staleness:

- **Integrity** (this stage): the current content matches the stored digest. Verified locally,
  offline, by recomputing the digest.
- **Staleness** (later): the original basis is still valid — catalogue, version, source, trust
  policy, platform or backend may have changed since the plan was built.

Stage C implements integrity only and records what is snapshotted (candidate identity, version,
source, compatibility verdict, trust level, backend, artifact digest, user constraints). It does
**not** contact the network for freshness, invents no source revision, and claims no catalogue
currency. Staleness is deferred: an integrity-valid plan is **not** executable and **not** ready.

## CLI

RFC-012 §12 prescribes `nexa plan install <spec>` (read-only planning, `--json`, `--dry-run`; no
`--apply`/`--execute`/`--confirm`/`--yes`). Stage C ships the library API (`nexa-exec::install_plan`)
and documents the recommended integration: a thin, strictly read-only CLI command that resolves a
query through the existing Stage B resolver, builds a plan with `InstallPlanBuilder`, and prints the
package, source, version, type, compatibility, trust, plan digest and integrity status.

A CLI command is deliberately **not** added in this stage. `apps/nexa-cli/src/cli.rs` states the
project's rule — "an unimplemented feature is absent rather than broken" — and Stage C cannot
verify a CLI wiring locally (the only compiler is CI). Adding an untested command would risk
breaking the workspace build. The command can be added as a thin wrapper over `install_plan` once
the library is covered by passing CI tests.

## Security review

| Property | Status |
|---|---|
| Digest does not mask trust/provenance errors | trust floor and compatibility are checked at build, before any digest is computed |
| No `unwrap()`/panic on user JSON | all decode paths return typed `PlanError` |
| No matching on message text | errors are matched by variant |
| No fictitious `Install` capability on any adapter | none added; the plan names a backend id only |
| No ranking or trust changes | ranking, trust floor and compatibility model are reused unchanged |
| Digest is not a signature/authentication/consent | documented explicitly above |
| Serialised plan always treated as untrusted | `UnverifiedPlan` wraps raw bytes; `verify` is the only safe entry |
| Single-backend invariant | a plan names exactly one backend; `MultiBackend` is a typed rejection |
| No auto-execution after deserialization | the plan type has no execute method |

## Guarantee → test table

| Guarantee | Test (group) |
|---|---|
| Plan builds from a resolver result with all fields preserved | A |
| Unknown / incompatible / below-floor / no-mechanism / no-artifact-digest rejected | A |
| Same input ⇒ same plan and digest (independent builds) | B |
| `None` vs `Some`, empty vs absent produce different digests | B |
| Re-serialisation does not change the digest | B |
| Unordered collections are order-independent | B |
| Every plan field changes the digest when changed (stated reason) | C |
| Tampering any serialised field fails verification | D |
| Digest substitution / absence / unknown algorithm are typed errors | D |
| Bad / empty JSON does not panic | D |
| Unknown plan version is a typed error | D |
| Build → serialise → deserialize → validate → recompute: same digest | E |
| JSON pretty-printing does not change the digest | E |
| Deserialization never auto-executes | E |
| A plan names exactly one backend; no rollback / consent / trust fields | F |
| `MultiBackend` is a typed reason | F |
| All tests run offline on in-memory data (no network, no real catalogue) | G |

Tests are defined by group in [`crates/nexa-exec/src/install_plan/tests.rs`] and
`#[cfg(test)]` modules within each source file. Counts below are the developer's tally of
`#[test]` functions, not CI results — Stage C code is pending CI verification.

| Group | Tests | Internal unit tests |
|---|---:|---:|
| A — plan building | 8 | — |
| B — determinism | 5 | — |
| C — per-field digest sensitivity | 12 | — |
| D — tampering | 7 | — |
| E — serialization round-trips | 3 | — |
| F — single-backend invariant | 3 | — |
| G — fully offline | 2 | — |
| Module-internal (canonical, model, digest, integrity, build) | — | 26 |

**Grand total: 66 `#[test]` functions** (40 in tests.rs + 26 module-internal).

## Forbidden items (Stage C)

No install / remove / upgrade, no download pipeline, no artifact fetching or extraction, no
package-manager commands, no `sudo`/`doas`, no installer adapters, no transaction execution, no
consent binding or tokens, no ownership registration, no journal migration 0008, no recovery, no
rollback execution, no multi-backend transaction, no auto-execution. No ranking or trust changes,
no fake capabilities, no new crates, no rewrites.

## Module layout (`crates/nexa-exec/src/install_plan/`)

- `model.rs` — `InstallPlanV1` and supporting types; canonical encoding (`to_canonical`).
- `canonical.rs` — hand-written canonical JSON encoder.
- `digest.rs` — `PlanDigest`, SHA-256 over canonical bytes with domain separation.
- `integrity.rs` — `PlanError`, `UnverifiedPlan`, `SerialisedPlan`, `IntegrityResult`.
- `build.rs` — `InstallPlanBuilder`, `PlanInput`.
- `tests.rs` — Stage C test groups A–G.
