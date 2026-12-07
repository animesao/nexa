# RFC-009 — Package publishing pipeline

Status: accepted.

## Problem

A package manager's security is bounded by what its catalogue contains. Today a package entry is
produced only by test fixtures (`nexa_repository::testing`). There is no way for a person to
create, validate, build, verify and publish a package, so the repository format is
unfalsifiable: nothing proves that a manifest which passes validation can actually be built, or
that a built package can be served and installed.

## Pipeline

```text
package.toml ──► validate ──► source check ──► build ──► verify output ──► describe
     │             │             │              │            │               │
     │       schema+rules   flake pinned   nix build    store path,      artefact
     │       licence policy  rev is a       (no root)    closure size,   manifest,
     │       systems         full revision               licence check   digests
     ▼
channel index entry ──► TUF targets ──► sign ──► repository tree ──► promote
                                                        │
                                                   (testing → stable)
```

Two binaries, because they serve different people and have different privileges:

- **`nexa-build`** — the author's loop. Runs in a checkout, builds as the invoking user, never
  touches keys, never writes to a repository.
- **`nexa-publish`** — the operator's gate. Validates, builds, verifies, then signs and writes a
  repository. Holds key access; refuses to run the build as root.

## `nexa-build`

| Command | What it does |
| --- | --- |
| `init <name>` | Writes a `package.toml` and a pinned flake, refuses an existing directory, refuses an id that is not a valid `PackageId`. |
| `validate` | Parses, validates, checks the flake ref is a full 40-hex revision, checks the declared systems are ones Nexa targets, checks the licence against the policy. |
| `build` | `nix build` of the pinned attribute with `--no-link --json`, records the outputs. |
| `test` | Installs into a throwaway profile via the transaction engine, runs nothing from the package, then removes it. Proves install/remove works. |
| `inspect` | Prints manifest, resolved outputs, closure size, and the licence decision. |

`build` never runs as root and never substitutes a sandbox flag to make a broken build pass.

## `nexa-publish`

| Command | What it does |
| --- | --- |
| `validate` | Everything `nexa-build validate` does, plus: the target channel exists in the repository, the version is not already published to that channel with different content (republishing identical bytes is idempotent; republishing different bytes with the same version is refused). |
| `package` | Produces the artefact metadata: manifest digest, output store paths, per-path digests and sizes, build inputs, Nix derivation hash. |
| `sign` | Assembles targets → snapshot → timestamp → root and signs them (RFC-007 D4 order). Refuses without a key set, refuses a key directory inside the repo tree unless it is explicitly flags as test material. |
| `publish` | validate + package + sign + write into a repository tree atomically, then re-verify the result with the *client* verifier (`RemoteRepository` over a `file://` base) before reporting success. |
| `promote <id>@<version>` | Moves an existing published package from `testing` to `stable`, rewriting only indexes and metadata. The artefact is **not** rebuilt: promotion proves the same bytes were already tested. |

### Idempotence and the "no rebuild on promotion" rule

Promotion copies the existing target entry, changes `custom.channel`, bumps the targets version,
and re-signs. The artefact digest and store paths are copied verbatim from the testing entry, so a
promoted package is bit-for-bit what was tested. This is why publishing stores a
`publication.json` per package version: it is the record promotion reads.

Publishing to the same channel twice with identical content is a no-op that exits 0 and says so.
With different content it is an error: silently replacing a published version would let an
attacker who compromises a targets key serve new bits under a version users already trust.

## Repository tree

```text
<repo>/
├── repository.json               descriptor (id, kind, channels, base URL)
├── metadata/
│   ├── root.json
│   ├── timestamp.json
│   ├── snapshot.json
│   └── targets.json
├── stable/index.json             channel index, digested in targets.json
├── testing/index.json
├── edge/index.json
└── packages/<id>/<version>/
    ├── package.toml              the reviewed manifest, digested in the index
    ├── publication.json          what was built and published (promotion source)
    └── artefact.nar              optional built output bundle
```

Every file that a client reads is either digest-pinned in `targets.json` or digest-pinned in a
channel index that is itself pinned in `targets.json`. Nothing is trusted because of where it is
stored.

## Safety invariants the tooling enforces

1. No publication without validation, build and verification in the same invocation
   (`--skip-build` exists only for re-signing an already-published tree and it requires an
   explicit `--accept-existing`).
2. No version replacement with different content.
3. Promotion does not rebuild.
4. The producing tool re-verifies with the consumer's code path before reporting success.
5. Keys are never written into the repository, and the repository never contains a secret.

## Consequences

- New crates: `nexa-signing` (keys, assembly, signing) and `nexa-publish-core` (the pipeline
  minus argument parsing, so both binaries and the tests share it).
- New apps: `nexa-build`, `nexa-publish`.
- The repository format gains `publication.json`; it is *not* required by clients, only by the
  publisher, so its absence never invalidates an installed repository.
