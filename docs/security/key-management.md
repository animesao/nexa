# Key management

Four roles, four keys, one rule: **a private key never leaves the machine that signs, and the
root key is not on that machine's normal path.**

## Roles

| Role | Signs | Rotation cadence | Where it should live |
| --- | --- | --- | --- |
| `root` | root metadata (and rotations) | years; changes rarely | offline medium, separate from publishing |
| `targets` | what may be installed | per publication | publishing host |
| `snapshot` | consistency of targets | per publication | publishing host |
| `timestamp` | freshness | per publication, most often | publishing host |

`nexa-signing` refuses to use one key for two roles (`tests/chain.rs::every_role_uses_a_different_key`),
because a single stolen key that can sign both timestamp and targets can withhold *and* replace.

## `nexa-signing` API

```rust
use nexa_signing::{KeySet, ExpiryPolicy, sign_chain, ChainVersions, plan_rotation};

let keys = KeySet::generate_in(&key_dir)?;   // or KeySet::load_from(&key_dir)?
let chain = sign_chain(&keys, targets, ChainVersions::after(&previous), &ExpiryPolicy::default(), now)?;
chain.verify(now)?;                          // the publisher proves its own output
```

- Key files are `<role>.key`, written `0600`; loading a file that is group- or world-readable is an
  error, not a warning (`SigningError::InsecurePermissions`).
- Keys are never written outside the directory given, never logged, and `KeyPair`'s `Debug`
  shows the role, key id and path — never the secret.
- `KeySet::generate` refuses to overwrite an existing set, so a mistyped path cannot destroy a
  key by regenerating over it.
- A key file whose recorded id does not match the key it contains is refused.

## Dev versus production

| | Development | Production |
| --- | --- | --- |
| Keys | `KeySet::generate()` into a temporary directory | generated once, on an offline machine |
| Storage | `target/test-keys/` (git-ignored) | hardware token, encrypted volume, paper |
| Root key | same directory as the rest | separate medium, brought out only to rotate |
| Publication | local test repository | a repository behind `https`, never a public registry |

Nothing in the workspace contains a real key. `.gitignore` excludes `target/test-keys/`, and the
test suite generates keys at runtime rather than checking fixtures in.

## Rotation

1. Generate the new root key(s) offline.
2. `plan_rotation(&current_root, &new_keys_per_role, new_expiry)` produces a plan: what is added,
   what is revoked, whether the new role definitions still meet their thresholds.
3. Publish the new root signed by **both** the old and new root keys.
4. Clients accept it because `verify_root` requires both thresholds.
5. Only then rotate the other roles; a client that has not synced since step 3 still works,
   because the old keys remain valid until the new root removes them.

Reverting a rotation is another rotation. There is no "un-publish" path, which is why step 2
exists.

## Revocation

Removing a key from a role's `keyids` in a new root revokes it for that role. It does not delete
anything the key already signed: everything it signed remains valid until it expires
(timestamp 24 hours, targets 90 days). That window is the reason a root compromise is severe and
the root key is kept offline.

## Compromise playbook

1. Take the repository offline (stop serving `metadata/`), so clients see a freeze rather than
   fresh-looking lies.
2. Rotate the affected role from a known-good machine, using the offline root key.
3. Publish the new root; clients that synced before the compromise accept it only if it carries the
   old root signature.
4. Tell users to sync. A client that has not synced since the compromise trusts the old root — an
   unavoidable gap in any TUF deployment without a separate notification channel.
5. Re-sign every publication made with the affected key and diff them against the build logs.
