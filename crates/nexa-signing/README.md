# nexa-signing

The **producing** half of Nexa's trust model: keys, metadata assembly, signing and rotation.

## What this crate owns

- Key generation, storage and the file-permission rules around it (`keys`).
- Assembling the `targets → snapshot → timestamp` chain and signing it in the only order that
  verifies, then verifying its own output with the client verifier (`assemble`).
- Rotating a root, as a plan the operator approves before anything is written (`rotate`).
- Writing a signed chain into a repository tree atomically (`repo`).

## What this crate deliberately does not own

- **Verification.** That is `nexa-security::tuf`. A client never links this crate, so an
  installed `nexa` contains no code that can mint a repository.
- **Building packages.** `nexa-publish-core` drives the build; this crate only signs what it is
  given.
- **Deciding what to publish, or to which channel.** The pipeline decides; this crate enforces
  what a valid signature means.

## Rules it enforces rather than documents

- Four roles, four different keys. `KeySet::generate` produces exactly that; nothing merges roles.
- Secret-bearing files are `0600`; a group- or world-readable key file is **refused at load**,
  not quietly accepted.
- Key ids are the SHA-256 of the public key, so an id cannot be chosen to collide or to impersonate
  a role.
- Generating a key set into a directory that already has one is refused: rotation is an explicit
  operation, never a side effect.
- Produced metadata is verified with `nexa_security::tuf` before it is written. Metadata Nexa
  cannot itself accept is never published.

## Test keys

`KeySet::generate()` uses the OS random source. Tests generate into a temp dir per test; the
repository contains no key material and `.gitignore` covers `target/test-keys/`.

There is no API that signs without a key, and no default key set.
