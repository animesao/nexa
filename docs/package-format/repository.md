# Repositories, channels and indexes

A Nexa repository is a static HTTPS tree. It has no API, no authentication of its own and no
server-side logic: any CDN, static file host or `rsync`-served directory can publish one.
Authenticity comes from signatures, not from the transport.

```
<base-url>/
  repository.json                 descriptor: id, kind, channels, trusted keys
  <channel>/
    index.json                    one entry per package version, signed
  <channel>/<id>/<version>/
    package.toml                  the manifest (its sha256 is in the index)
  <channel>/<id>/<version>/*.nar  optional artefact
  metadata/
    root.json  timestamp.json  snapshot.json  targets.json     TUF chain
```

## `repository.json`

```json
{
  "format": 1,
  "id": "nexa-official",
  "name": "Nexa Official",
  "kind": "official",
  "base_url": "https://packages.nexa.dev/",
  "channels": ["stable", "testing"],
  "trusted_keyids": ["stable-root-2026"],
  "generated_at": "2026-12-01T00:00:00Z"
}
```

- `id` is permanent and becomes part of every resolution result. It may contain only `a-z`,
  `0-9` and `-`.
- `kind` is `official`, `community` or `local`. Trust policy is applied per kind: community
  repositories are opt-in, and only `official` (and `local`) are trusted by default.
- `base_url` must be `https` (or `file` for a local mirror). `http` is rejected.
- `channels` must be non-empty and contain no duplicates.
- `format` is checked against the highest format the client understands; a newer repository
  is refused rather than partially understood.

## Channels

Three channels, most conservative first: `stable`, `testing`, `edge`.

- A repository declares which channels it serves; a channel it does not serve cannot be
  installed from it.
- Trust policy defaults to `stable` only. `trusting testing`/`edge` is an explicit decision.
- Resolution is channel-first: Nexa asks the requested channel, and only falls back to other
  channels when `allow_fallback` is set. Within a channel, the newest version supporting the
  target system wins.

## `<channel>/index.json`

```json
{
  "format": 1,
  "repository": "nexa-official",
  "channel": "stable",
  "generated_at": "2026-12-01T00:00:00Z",
  "packages": [
    {
      "id": "firefox",
      "version": "128.0.0",
      "systems": ["x86_64-linux", "aarch64-linux"],
      "manifest_sha256": "sha256:9f2c…",
      "manifest_path": "stable/firefox/128.0.0/package.toml",
      "artefact_path": "stable/firefox/128.0.0/firefox.nar",
      "artefact_sha256": "sha256:4a71…",
      "artefact_size": 73400320,
      "summary": "Mozilla Firefox web browser",
      "extra": { "store_path": "/nix/store/…-firefox-128.0.0" },
      "published_at": "2026-11-30T12:00:00Z"
    }
  ],
  "signature": { "keyid": "stable-targets", "signature": "…" }
}
```

Index rules, enforced on load:

- `format` may not exceed the client's supported version.
- `repository` must match the descriptor that served it (`Inconsistent` otherwise).
- Each entry needs a non-empty `id`, at least one system, a well-formed `manifest_sha256`,
  and a `manifest_path` that is relative and contains no `..`.
- `(id, version)` may appear only once per channel index.
- Artefact fields are optional: a package may be served only by a binary cache, in which case
  `extra.store_path` names the path the cache can substitute.

The `signature` field is ed25519 over the canonical JSON of the document without that field.

## Verification chain

1. The client pins a `root.json` per repository id, shipped with Nexa and rotated only through
   a verified root update.
2. `root` → `timestamp` → `snapshot` → `targets`: each role's signatures are checked against
   the keys and thresholds the previous role delegates, with explicit expiry.
3. `targets` names the digest of the channel index, which is fetched and checked against it.
4. Each `package.toml` fetched later is checked against the digest in the *index*, and the
   index itself was covered by `targets`.
5. If an artefact is downloaded, its digest must match `artefact_sha256`.

Version numbers may only increase (`TrustedVersions`), so a replayed old index is rejected even
if its signature is genuine. Expiry plus `TrustPolicy::max_metadata_age_secs` bound how stale
a cached copy may be.

## Caching

`nexa-repository`'s `MetadataCache` stores verified responses keyed by URL with their digest,
under `$XDG_CACHE_HOME/nexa/repository`. A corrupt or oversized cache entry is treated as
absent, never as a hit. The same code path is used for conditional requests, so an unchanged
index costs one HEAD.

## Local repositories

`LocalRegistry` is the offline half: the same directory layout, no network, no signatures
required. It is what tests, `nexa-build publish --local` and the fixture in
`nexa_repository::testing` use. Manifests are still digest-checked against the index on every
read, so a hand-edited manifest is rejected even locally.

## Publishing

`nexa-publish` (not implemented yet) will: validate the manifest, refuse unpinned flakes and
`path:` builds, capture `nix flake metadata` locked inputs, compute digests, write the index
entries, sign with a targets key, and produce a pull request against the repository's index.
