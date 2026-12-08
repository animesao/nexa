# Trust model

This document is the one-page version of *what Nexa believes, and on what evidence*. Each claim
names the code that enforces it, so the claim can be checked rather than taken on faith.

## Trust anchors

| Anchor | Established by | Changeable by |
| --- | --- | --- |
| A repository's root keys | a pinned fingerprint (`--root-key`) or explicit first-use consent | a signed root rotation, requiring old **and** new root keys |
| A package's identity | a signed manifest plus a digest of its bytes in the channel index | a new version; never by editing an existing one |
| A build's output | Nix store-path hashes and cache signatures | Nix |
| The local state database | the user's filesystem permissions | anyone with write access — it is a cache, not authority |

The first row is the only anchor Nexa introduces. Everything below it is derived.

## The chain, in order

```
fingerprint (out of band)  ─┐
                            ├─► root.json ─► timestamp ─► snapshot ─► targets ─► index ─► manifest
first-use consent ──────────┘
```

1. **Root.** Accepted only if its fingerprint is pinned or first-use was requested
   (`nexa_repository::trust::accept_first_root`). Later roots require a threshold of signatures
   from both the trusted root's root role and the new root's (`verify_root`).
2. **Timestamp.** Signed by the timestamp role, unexpired, and not older than what the client
   already accepted (`verify_timestamp`).
3. **Snapshot.** Its version, length and digest must equal what the timestamp promised
   (`verify_snapshot`).
4. **Targets.** Same promise check against the snapshot, plus its own expiry and rollback checks
   (`verify_targets`).
5. **Index and manifest.** Must appear in `targets` with matching digests; the manifest must also
   match the digest its index entry records (`nexa_sync::pipeline`, `LocalRegistry::manifest`).

## Assumptions

- The machine's clock is roughly right. A badly wrong clock makes everything look expired; Nexa
  reports the expiry rather than ignoring it.
- The user can obtain a fingerprint out of band (a website, a signed release note, a colleague).
  If they cannot, `--trust-on-first-use` is the honest alternative, and it is opt-in.
- The OS key store, the CA bundle and ed25519-dalek are sound. Nexa implements no cryptography.

## What a compromise gives an attacker

| Compromised asset | Attacker can | Attacker cannot |
| --- | --- | --- |
| `targets` key | publish a new version of any package | roll metadata back, remove history, replace an existing version (refused by the publisher), seize the root |
| `snapshot` key | nothing useful alone: the snapshot only vouches for targets | change targets content |
| `timestamp` key | withhold updates (a freeze), which clients notice at expiry | change what any document says |
| `root` key | rotate keys and then do anything above | act without the old key's signature on the rotation, unless it also has the old key |
| A mirror | serve stale metadata (refused by version checks) or deny service | alter content |

## Freshness and freeze

Every role has an expiry: root 365 days, targets 90, snapshot 30, timestamp 24 hours. A
repository that stops publishing fails closed. Clients can detect it because:

- a sync refuses expired metadata;
- a verified copy records the earliest expiry it was built from, and reading it for new work
  fails once that passes (`SyncError::OfflineExpired`);
- `nexa repo list` shows when the copy was synced and whether it has expired.

## Separation of duties that Nexa actually enforces

- **Root key ≠ publish key.** `nexa publish` takes a `KeySet`; rotation is a separate operation
  (`nexa_signing::rotate`) with its own plan, and the root key may live in a different directory
  or on different media.
- **Signing ≠ verifying.** `nexa-signing` produces metadata; `nexa-security` verifies it; the
  publisher verifies its own output through the verifier before returning.
- **Metadata ≠ content.** TUF says which bytes are named; Nix says whether the bytes build what
  they claim.

## Limits, stated plainly

- There is no revocation list. Revoking a key means a root rotation that removes it; a client that
  has not synced since keeps trusting the old root until it does.
- Delegated targets (per-package signing by different maintainers) are not implemented; the single
  targets role signs every package in the repository.
- A compromised root key defeats everything. That is inherent to TUF and is why the root key is
  meant to be offline.
