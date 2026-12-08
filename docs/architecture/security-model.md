# Security model

Three different integrity mechanisms meet in Nexa, and confusing them is the most common way a
package manager ends up trusting something it should not. This document states what each one
proves.

## The three signatures

| Mechanism | Answers | Implemented in | Does **not** answer |
| --- | --- | --- | --- |
| TUF metadata signatures | "did the repository's keys authorise this index and these manifests?" | `nexa-security::tuf`, driven by `nexa-repository`, `nexa-sync` | whether the artefact is what was built |
| SHA-256 digests in metadata | "are these the exact bytes the signatures covered?" | `nexa-security::hash`, `LocalRegistry` | who produced them |
| Nix binary-cache signatures | "did a trusted cache build this store path?" | Nix itself | whether Nexa's repository wanted it |

Nexa never substitutes one for another. A store path from a valid cache is still only installed
because a signed manifest asked for it; a manifest from a valid chain does not make the store path
trustworthy if the cache that provides it is not trusted by Nix.

## Trust establishment for a remote repository

TUF authenticates *updates*, not the *first* document. `nexa sync` therefore refuses to adopt a
root it has not been told to trust:

1. `nexa repo add <id> <url> --root-key <fingerprint>` pins the fingerprint of the root keys
   (`nexa_repository::trust::root_fingerprint` — SHA-256 over the sorted root-role key ids and
   key material).
2. The first sync fetches `metadata/root.json`, computes the fingerprint and compares. A mismatch
   is refused even when first-use consent was given: something that pinned is authoritative.
3. `--trust-on-first-use` accepts an unpinned root, and is the only way to do so.
4. Every later root goes through `verify_root(candidate, Some(&trusted), ...)`, which requires a
   threshold of both the old root role and the new one — a compromised signing key cannot seize
   the repository by publishing a root that only it signed.
5. The accepted root is stored (`repositories.trusted_root`) and used as the chain start next time.

## Update order

Always root → timestamp → snapshot → targets, with the promise from the previous document checked
before the next is parsed:

- `timestamp.meta["snapshot"]` must match `snapshot.json`'s version, length and digest.
- `snapshot.meta["targets"]` must match `targets.json`'s.
- Every index and manifest the client reads must appear in `targets`, and its digest must match.

Versions are compared against what the client already accepted (`TrustedVersions`), so an older
document is refused as a rollback. Expiry is checked against the local clock; an expired document
is refused, not refreshed silently.

## Cache integrity

`nexa sync` writes into `<cache>/repositories/<id>/staging/` and swaps it in with two renames:

```
current/   ← live, verified copy        previous/  ← old copy during the swap
```

A failure at any point leaves `current/` untouched. A crash between the renames leaves a complete
`previous/`, which `Store::recover` puts back on the next run. Nothing in a half-written copy is
ever read: the copy is only live once it has a `sync.json` record.

## Offline behaviour

A verified copy carries the earliest expiry among its metadata documents. When that passes:

- `nexa sync --offline` reports the age and `expired: true`, and still prints what is there.
- Reading it for new work (`search`, `info`, `install`) fails with an instruction to sync.

Nothing silently reuses expired metadata for a new decision, which is the failure mode that makes
freeze attacks work in the first place.

## Key management

| Rule | Where it is enforced |
| --- | --- |
| One key per role, four distinct keys | `KeySet::generate`, `tests/chain.rs` |
| Key files are `0600` and refused otherwise | `nexa-signing::keys` |
| No private key in the repository, the workspace or the logs | `KeySet` never derives `Debug`/`Display` from secret material; `.gitignore` has `target/test-keys/` |
| Root key apart from the publish path | `nexa publish` needs a `KeySet`; the root key may be supplied from a separate directory, and rotation is a separate command (`plan_rotation`) |
| Test keys only in tests | `KeySet::generate()` in tests; production publication requires explicit paths |

## What Nexa does not defend against

- **Root.** A local root attacker can rewrite the store, the cache and the state database.
- **A compromised publisher with the targets key.** It can publish a new package version. It
  cannot remove an old version from history, cannot roll metadata back, and cannot seize the root
  without the root keys.
- **Nix itself.** Cache key handling and NAR integrity are Nix's; Nexa relies on them.
- **A user who types `--trust-on-first-use` for a repository they cannot verify out of band.**
  The flag is an informed decision, not a default.
