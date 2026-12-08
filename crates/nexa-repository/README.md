# nexa-repository

Everything about *where packages come from*.

## Layout of a repository (static HTTPS, no server required)

```text
<base>/
├── repository.json           index: id, kind, channels, keys, format version
├── metadata/                 TUF metadata (root, timestamp, snapshot, targets)
├── stable/index.json         channel index (packages), hash-protected by TUF targets
├── testing/index.json
├── edge/index.json
├── stable/<id>/<version>/package.toml
└── stable/<id>/<version>/artefact.nar   (optional; usually a Nix binary cache is used)
```

The channel index is *not* trusted on its own: it is listed in TUF `targets` together with
its SHA-256 and length, so tampering is detected before a single manifest is read.

## Modules

- `index` — `RepositoryIndex` and `ChannelIndex`, versioned formats with strict validation.
- `registry` — `LocalRegistry`: load a directory (or an extracted snapshot), search, info,
  dependency inspection. Used by tests, `nexa-build publish --local` and offline installs.
- `source` — `RepositorySource` trait plus `RemoteRepository`, which chains
  network → TUF verification → index.
- `cache` — bounded on-disk metadata cache with validators and generator versioning.
