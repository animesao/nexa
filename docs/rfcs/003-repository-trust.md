# RFC-003 - Signed static repositories

**Status:** accepted · implemented in `nexa-security`, `nexa-repository`, `nexa-network`

## Problem

Packages must be installable from ordinary static hosting, and a compromised mirror, CDN or
TLS endpoint must not be able to substitute packages.

## Design

A repository is a directory tree served over HTTPS. Authenticity is TUF:

- `root.json` is pinned per repository id and rotated only through a verified root update;
- `timestamp` → `snapshot` → `targets` delegate keys and thresholds, each with an expiry;
- `targets` names the digest of every channel index;
- each channel index names the digest of every manifest and artefact;
- all signatures are ed25519 over canonical JSON (`nexa_security::tuf::canonical_bytes`).

Version numbers only increase (`TrustedVersions`), so a genuine-but-replayed old index is
rejected. `TrustPolicy` bounds metadata age on top of signed expiry, gates channels
(`stable` only by default) and repository kinds (community is opt-in), and refuses unfree or
restricted packages unless enabled.

## Rejected alternatives

- **Trust-on-first-use keys.** Turns a first-contact compromise into a permanent one.
- **Signing every package individually with one global key.** A single leak compromises every
  repository; TUF's role separation limits blast radius and allows key rotation.
- **GPG signatures.** Weaker defaults, harder to verify programmatically, and a large parser
  surface for a small benefit over ed25519 with a pinned trust root.

## Consequences

Publishing requires key handling out of band (Phase 9 tooling). Offline mirrors fail closed
once metadata expires; this is the intended trade-off and is documented for users.
