# Repository architecture

A Nexa repository is a directory tree served over HTTPS (or read from disk). It has two halves:
**signed metadata** that says what may be installed, and **content** that is worth installing.
The two are bound together by digests inside the signed metadata, so a mirror that alters a
single byte of content cannot make it installable.

```
repository/
├── repository.json            descriptor: id, name, kind, channels, base_url
├── metadata/
│   ├── root.json              who may sign for this repository
│   ├── targets.json           digest of every file a client reads
│   ├── snapshot.json          version + digest of targets.json
│   └── timestamp.json         version + digest of snapshot.json
├── stable/index.json          channel index: one entry per package version
├── testing/index.json
└── packages/<id>/<version>/package.toml
```

## The four documents

| Document | Written by | Signed by | Expires after |
| --- | --- | --- | --- |
| `root.json` | `nexa publish`, rarely | root keys (old *and* new on rotation) | 365 days |
| `targets.json` | every publication | targets keys | 90 days |
| `snapshot.json` | every publication | snapshot keys | 30 days |
| `timestamp.json` | every publication | timestamp keys | 24 hours |

Thresholds are per role and are enforced at verification time
(`nexa_security::tuf::RoleDef::validate`, `RoleVerifier::verify`): a role with threshold 2 needs
two *distinct* keys that both verify. Keys are ed25519; a key's id is part of the metadata, but
the verification path never trusts it — it looks the key up in the root and verifies with the
key material found there.

## What is a target

Everything a client reads is a target, so nothing arrives unauthenticated:

- `repository.json` — a substituted base URL would redirect every later fetch.
- `<channel>/index.json` — the list of installable versions.
- `packages/<id>/<version>/package.toml` — the manifest, and the digest the channel index also
  records (a second, independent binding).

Artefact digests (the store path or NAR a manifest points at) live in the manifest and are
checked by Nix on substitution; they are *not* TUF targets, because a repository does not store
the artefacts. The three digest namespaces never mix:

| Digest | Covers | Checked by |
| --- | --- | --- |
| TUF target `sha256` | `repository.json`, indexes, manifests | `nexa sync`, `RemoteRepository` |
| Manifest/`PackageEntry.manifest_sha256` | the exact bytes of `package.toml` | `LocalRegistry`, resolver |
| NAR / store-path hash | the built output | Nix, on substitution and `nix store verify` |

## Channels

There are three: `stable`, `testing`, `edge`. Each has its own `index.json` in the same
repository and therefore its own target. Promotion copies a `PackageEntry` from one channel's
index to another and re-signs; it never rebuilds, so what lands in `stable` is bit-for-bit what
was tested in `testing` (`nexa_publish_core::pipeline::promote`).

## Publication is a commit protocol

`nexa_publish_core::pipeline::publish` performs, in order:

1. `validate` — format, pinned 40-character flake revision, supported backend, channel match.
2. Write the manifest and the channel index (index written last, digest first).
3. Re-sign the whole chain: new targets, new snapshot, new timestamp.
4. Verify the result the way a client would, by reading it back.

A repository that fails step 4 is a bug in the publisher, not in the client, and the caller sees
it before anything is served.

## Republishing

- Identical bytes for an existing version: succeeds, changes nothing (`changed = false`).
- Different bytes for an existing version: refused (`PublishError::AlreadyPublished`).

The second rule is the one that matters. Without it a compromised targets key could serve new
code under a version users already trust and pinned in their history.

## Local registry, remote repository, verified copy

`nexa-repository` exposes three ways to read a repository, all producing the same validated
types:

| Type | Reads from | Trust |
| --- | --- | --- |
| `LocalRegistry` | a directory (`paths.registry`) | whatever the directory contains; digests are re-checked on every manifest read |
| `RemoteRepository` | HTTPS + TUF | verified chain, per call |
| `nexa_sync::VerifiedCopy` | the cache a `nexa sync` wrote | verified once, at sync time; used offline afterwards |

`search`, `info` and `install` read a `LocalRegistry` — either the configured `paths.registry`
or the live verified copy. They never touch the network, so a query cannot be answered with
unverified metadata, and an offline machine keeps working until the copy expires.
