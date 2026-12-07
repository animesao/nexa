# RFC-007 — Signing and key management

Status: accepted. Supersedes the signing sketch in RFC-003, which specified the TUF *format*
but left key handling, key separation and the operator workflow undefined.

## Problem

RFC-003 established that repository metadata is TUF-signed and that artefacts are
digest-pinned. `nexa-security` implements the verification half: role thresholds, expiry,
version monotonicity, parent-child hash promises. Nothing implements the *other* half — the
side that creates keys, signs metadata, rotates keys and refuses to publish with the wrong
key. Without it only a test fixture can produce a valid repository, so `stable` cannot exist.

A signing design fails in three ways that are easy to miss:

1. **Key confusion.** One key used for root, targets and timestamp turns a single leaked
   signing key into a total compromise: the attacker can mint a root that trusts only their
   own keys.
2. **Mixing up provenance and authenticity.** A valid targets signature proves that the
   *catalogue entry* is authentic. It says nothing about whether the bits in an artefact are
   the ones the builder produced. Those are separate guarantees with separate mechanisms.
3. **Convenience shortcuts.** Reading a key from an environment variable, or defaulting to
   "unsigned if no key is available", makes the secure path optional. Once it is optional,
   it is off.

## Decisions

### D1. Four roles, four keys, no sharing

`root`, `targets`, `snapshot` and `timestamp` each get their own key. Root has threshold 1 for
a single-operator repository and supports more; the verifier already enforces thresholds.
Key ids are the SHA-256 of the *canonical key material*, not the public key hex, so a key id
is stable across encodings and cannot be chosen to collide with a role name.

Delegated targets (TUF delegations) are **not** implemented. Nexa's partitioning unit is the
repository, which already has its own root; per-channel delegation would add a second way to
express authority for no gain at this scale. The targets payload carries channel information
in the target's `custom` map instead.

### D2. Private keys never live where the workspace can see them

The workspace forbids committing key material structurally, not by convention:

- keys live under an operator-chosen directory (`--keys DIR`), default `$XDG_CONFIG_HOME/nexa/keys`;
- that path is outside any Cargo workspace member and is git-ignored by `.gitignore` for the
  in-repo test location (`target/test-keys/`);
- `nexa-publish` refuses to start if the key directory resolves inside the repository tree
  *unless* the caller passed the explicit `--allow-test-keys` flag, and then it reports the
  location loudly as **test material**;
- key files are written with mode `0600`, directories `0700`;
- no key is ever written to a log, an error message, a JSON output, or the state database.

An in-memory `secrecy::SecretBox`-style zeroising buffer is used for the seed so a core dump or
a `Debug` of a neighbouring struct is not a key disclosure.

### D3. Test keys are generated, never committed

`KeySet::generate_for_test()` produces four keys from `getrandom` in a temp directory, plus a
`root.json` that only trusts them. Integration tests call it; CI never needs a key file. There
is no code path that ships a key.

### D4. Signing is an explicit pipeline step with a precondition

Publishing (`nexa-publish publish`) signs in a fixed order — targets → snapshot → timestamp →
root — because each role's payload *contains the digest of the next one*:

```text
targets.json      (lists packages, their manifests, artefacts, store paths)
   ↓ digest + length
snapshot.json     (version, expiry, sha256 of targets.json)
   ↓ digest + length
timestamp.json    (version, expiry, sha256 of snapshot.json)  ← short expiry
   ↓
root.json         (keys + thresholds; signs itself)
```

Signing the wrong order produces metadata that the client rejects on the first hash check, which
is exactly what the test `signing_in_the_wrong_order_is_rejected` asserts.

### D5. Signature kinds are distinct and documented in the format

| Mechanism | Protects | Verified by |
| --- | --- | --- |
| TUF role signatures | *metadata authenticity*: this catalogue, this version, from this key | `nexa-security::tuf` |
| `TargetEntry.sha256` / `length` | *artefact bytes*: this file, exactly | `nexa-security::tuf::verify_artefact` |
| `PackageEntry.manifest_sha256` | *manifest bytes*: the reviewed `package.toml` | `LocalRegistry::manifest` |
| Nix store path + `NixBackend::verify` | *substituted store content*: what Nix will install | `nexa-backend-nix` |
| Binary-cache signatures | *Nix's own trust in a substituter* | Nix, not Nexa |

Nexa never treats a valid TUF signature as evidence that an artefact is safe to run. The TUF
chain authenticates the *decision*; the digest authenticates the *bytes*; Nix authenticates the
*store closure*. All three are required, and each is checked by a different component.

### D6. Rotation is both-branch and therefore reversible

A new root must be signed by a threshold of the *old* root's keys and of the *new* root's keys.
The verifier enforces this already. Consequences the tooling must respect:

- `nexa-publish rotate-root` writes `root.N+1.json` and does **not** delete the old key
  material on its own: a threshold-2 root that cannot be completed is a bricked repository;
- revocation is a rotation to a root that drops the compromised key id, which is why the
  firmware-style "sign an empty revoke list" shortcut is not offered;
- the operator guide states the recovery procedure (offline root key, second operator, or a
  re-trust bootstrap) because no software can fix a lost threshold by itself.

## Key file format

A key file is a small TOML document so an operator can inspect it without tooling:

```toml
# nexa key -- test material only, never commit
role    = "targets"
keyid   = "b7c3…"          # sha256 of the public key, hex
scheme  = "ed25519"
public  = "1f2e…"          # hex, 32 bytes
secret  = "9a8b…"          # hex, 32 bytes; the seed
created = "2026-12-07T10:00:00Z"
```

Public-only files omit `secret` and are what get published inside `root.json`. A file that has a
secret is created `0600`; the loader refuses a secret-bearing file that is group- or
world-readable rather than silently accepting a leaked key.

## Consequences

- `nexa-signing` is a new crate: key handling, metadata assembly, signing, rotation, and the
  repository *producer* side. `nexa-security` keeps the *consumer* side (verification) so a
  client never links code that can sign.
- The repository layout gains `metadata/` (the four signed documents). Everything else
  (`repository.json`, `<channel>/index.json`, package manifests) stays as RFC-003 defined it,
  now digested inside `targets.json`.
- The state database gains the verified root and the trusted versions per repository
  (`repositories.trusted_root`, `.versions`, `.metadata_fetched_at`), because rollback
  protection must survive a process restart. See migration 3.
