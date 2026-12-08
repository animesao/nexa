# RFC-008 — Remote repository synchronisation (`nexa sync`)

Status: accepted.

## Problem

`nexa install` reads a `LocalRegistry` — a directory. A remote repository already has a
verifying client (`nexa_repository::RemoteRepository`) plus an HTTP fetcher with TLS, timeouts,
size limits and cross-origin redirect refusal, but nothing wires them into the CLI, and nothing
persists what was verified. Two consequences:

1. A user cannot use a hosted repository at all.
2. Rollback protection is per-process: a restarted `nexa` forgets which metadata versions it
   has seen, so a malicious mirror can serve an old, validly signed `terminated` snapshot to a
   fresh process and the client would accept it. That is a real attack, not a theoretical one.

## Design

### The sync pipeline

```text
RepositoryRecord (state db: url, kind, trusted root fingerprint)
   │  (1) read local trust state
   ▼
Fetch root.json ──► verify against the *pinned* root (both-branch rotation)
   │  (2) continue only with the verified root
   ▼
Fetch timestamp.json ──► verify threshold, expiry, version ≥ trusted
   ▼
Fetch snapshot.json  ──► verify threshold, expiry, version, and the digest
   │                      that timestamp promised for it
   ▼
Fetch targets.json   ──► verify threshold, expiry, version, and the digest
   │                      that snapshot promised for it
   ▼
Fetch <channel>/index.json ──► verify digest against targets, then parse+validate
   ▼
Stage into cache/staging/<repo>/<new-version>/  (never into the live tree)
   ▼
fsync + atomic rename  ──►  live cache now points at the new generation
   ▼
Persist TrustedVersions + new root in the state db (single transaction)
```

Only after that last step does anything read the new data. A failure at any point leaves the
previous generation live: the rename is the commit point.

### Trust bootstrap

A repository is usable only after its root of trust is known. Three ways to establish it, in
order of preference:

1. **Pinned fingerprint** — the operator writes `nexa repo add --root-key <sha256>` (the id of a
   root key). The first sync must produce a root whose role contains that id.
2. **Shipped root** — an installed distribution ships `metadata/root.json` for the official
   repository and records it during package installation.
3. **Explicit trust on first use** — `nexa repo add --trust-on-first-use` stores the fetched
   root and prints its fingerprint plus the instruction to verify it out of band. This is
   offered because it is honest, and it is *never* the default: `nexa sync` on an unpinned
   repository fails with a message telling the operator which flag to use.

A new root is never accepted merely because the server sent it. Rotation requires old+new key
signatures (RFC-007 D6).

### Cache layout and atomicity

```text
$XDG_CACHE_HOME/nexa/repositories/<id>/
├── generations/
│   ├── 7/                 ← live (symlink target: "current")
│   │   ├── metadata/{root,timestamp,snapshot,targets}.json
│   │   ├── stable/index.json
│   │   └── repository.json
│   └── 6/                 ← previous, kept for one generation
├── current -> generations/7
└── state.json             ← {versions, fetched_at, expires_at, root_fingerprint}
```

The live pointer is a symlink; switching it is a single `rename` of a fresh symlink over the
old one. Concurrent `nexa` processes therefore see either the whole old generation or the
whole new one — never a half-written index. Stale generations beyond the previous one are
deleted only after the switch succeeded.

Why not write files in place? Because a crash between "index written" and "targets written"
leaves metadata that disagrees with itself, and the next run would have no way to tell that from
a malicious mirror.

### Freshness and offline mode

`state.json` records `fetched_at` and the timestamp's `expires`. Three distinct behaviours, and
the CLI says which one it is in every relevant message:

| Situation | `search`/`info`/`install` | `nexa sync` |
| --- | --- | --- |
| fresh (now < expires) | use it, silent | refresh if `--refresh`, else no-op |
| stale but present (expires passed) | use it, **warn with the age** | fetch |
| absent | error with `nexa sync <repo>` in the message | fetch |

A stale cache is still *verified* data — refusing to install offline because a timestamp expired
would make the tool useless on a plane. What is forbidden is using expired metadata to *extend*
trust: `nexa sync` always fetches a fresh timestamp and fails if the repository's timestamp has
expired, because that is the freeze-attack signal.

### Integration with search and install

`Context::registry()` currently returns a `LocalRegistry` over `paths.registry`. It will return
one over a **materialised** view: a directory assembled from the cache generations of every
enabled repository (one subdirectory per repository, in trust order), so the resolver keeps its
single-registry interface and every read stays digest-checked. `search` never touches the
network: it reads the materialised view. `install` additionally requires that the artefact it
downloads is the one named in a *verified* targets entry for a repository whose trust state is
current.

## Rejected alternatives

- **Trust the newest metadata on the server (no local version state).** Fails rollback and
  freeze protection entirely; a mirror can serve an old signed snapshot forever.
- **A database as the metadata store.** SQLite is the state store and holds *policy* (which
  repositories, which root). Metadata is verified bytes that must be moved atomically; the
  filesystem does that with one rename, and keeping the two separate means a corrupt database
  cannot corrupt a verified catalogue.
- **Fetching indexes lazily on every search.** Makes search network-dependent and turns a
  malicious mirror into a per-command risk instead of a per-sync risk.
- **Trust-on-first-use by default.** Silent TOFU is how the ecosystem ends up with unfixable
  trust roots.

## Consequences

- New migration (`0003_repository_trust`) adding `trusted_root`, `versions`, and
  `metadata_fetched_at` to `repositories`.
- `nexa sync` gains `--all`, `<repo>`, `--refresh`, `--json`, and reports per repository:
  channel versions, metadata age, expiry, and what changed.
- `repo add` gains `--root-key <id>` / `--trust-on-first-use`, and refuses neither silently.
- Tests run against a loopback HTTP server (plaintext is already permitted for loopback only,
  and only when the fetcher policy says so) plus a `file://` transport, so no test touches the
  internet.
