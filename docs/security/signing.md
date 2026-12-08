# Signing

Two things in Nexa are signed, by two different mechanisms, for two different reasons. They are
never interchangeable.

## 1. Repository metadata (TUF, ed25519)

**What it proves.** The holder of the role key authorised this exact document.

**How.** Signatures cover `serde_json::to_vec(&signed)` — the canonical JSON of the payload, with
`BTreeMap` ordering making it deterministic (`nexa_security::tuf::canonical_bytes`). Keys are
ed25519 via `ed25519-dalek`; Nexa implements no cryptography.

```json
{
  "signed": { "version": 4, "expires": "…", "targets": { … } },
  "signatures": [ { "keyid": "…", "sig": "…" } ],
  "type": "targets"
}
```

**Verification** (`RoleVerifier::verify`):

- only key ids listed in that role may count;
- each key id counts at most once (a duplicated signature cannot reach a threshold);
- the key material is looked up in the root by id and verified against the document — the id in
  the signature is a *lookup key*, never a claim;
- unknown signers are ignored, and a role is only satisfied at its threshold.

**What it does not prove.** That the artefact the manifest names is safe, or that the cache serving
it is trusted. Those are the other two mechanisms.

## 2. Content (SHA-256)

**What it proves.** These are the exact bytes some signed metadata named.

| Digest | Over | Where recorded |
| --- | --- | --- |
| TUF target `sha256` | `repository.json`, `<channel>/index.json`, each `package.toml` | `targets.json` |
| `PackageEntry.manifest_sha256` | the same `package.toml` bytes | the channel index |
| `TargetEntry.manifest_sha256` | the same bytes again, from the metadata side | `targets.json` |

The duplication is deliberate: an index that points at a manifest the signed targets does not list
is rejected, and a manifest whose bytes do not match its index entry is rejected, even if both
signatures are valid.

## 3. Nix binary-cache signatures (not Nexa's)

**What it proves.** A cache that Nix trusts built this store path.

Nexa passes cache settings through to Nix and reads `nix store verify` results, but never
re-implements cache signing. A cache is trusted because the user configured its key, not because
`nexa` added it — the NixOS module in `nix/modules/nexa.nix` adds a substituter with `mkAfter` and
deliberately does not add its key.

## Publishing order

```
manifest ─► channel index ─► targets ─► snapshot ─► timestamp ─► write atomically ─► verify
```

`nexa_publish_core::pipeline::publish` writes content first, then indexes, then the chain, then
verifies the result with the client verifier. `nexa_signing::repo::write_chain` stages
`metadata.staging/` and swaps it in with renames, so a reader never sees a half-written chain.

## Test keys

The test suite generates fresh keys at runtime (`KeySet::generate()`), signs real chains, and
asserts that a client accepts them and rejects tampered variants. No key material is committed:
`target/test-keys/` is git-ignored, and the tests assert that a world-readable key is refused
rather than used.
