# The Nexa package manifest (`package.toml`)

Every Nexa package is described by one TOML file, `package.toml`. The manifest is *data*, not
code: a package cannot ship a shell script, a hook or a build command. Everything needed to
build, verify, resolve and display the package is expressed as fields with validated types.

The machine-readable rules are `schemas/package.schema.json`; the authoritative implementation
is `crates/nexa-manifest`. A test (`crates/nexa-manifest/tests/schema_consistency.rs`) fails CI
if the schema and the validator disagree on licences, categories, channels, dependency kinds
or package-id limits.

## Complete example

```toml
schema = 1

[package]
id = "firefox"
name = "Firefox"
version = "128.0.0"
description = "Mozilla Firefox web browser"
license = "MPL-2.0"
homepage = "https://www.mozilla.org/firefox/"
source_url = "https://github.com/mozilla-firefox/firefox"

[compatibility]
systems = ["x86_64-linux", "aarch64-linux"]
min_nexa = "0.1.0"

[repository]
channel = "stable"

[[dependencies]]
id = "libdbus"
kind = "runtime"
version = ">=1.14, <2"

[[dependencies]]
id = "gtk3"
kind = "build"

[[dependencies]]
id = "libre-office"
kind = "conflict"

[build]
backend = "nix"
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "firefox"
unfree = false

[metadata]
maintainer = "Nexa Core <core@nexa.dev>"
categories = ["browser", "internet"]
keywords = ["web", "browser", "mozilla"]
definition_license = "MIT"
```

## Rules that apply to every manifest

- `schema` is mandatory and must be `1`. A missing or newer `schema` is a hard error, checked
  before anything else so a future format never gets half-parsed.
- Unknown fields are rejected (`deny_unknown_fields`). A typo fails loudly instead of being
  ignored, and an old client cannot silently discard a field whose meaning changed.
- Every URL must be `https`. `http` is rejected, not warned about.
- `package.id` is the identity of the package and never changes when the version does:
  `2..=64` characters of `a-z`, `0-9`, `-`; must start and end alphanumerically; no `--`;
  reserved ids (`nexa`, `system`, `core`, `metadata`, `registry`, `profile`, `generation`,
  `root`) are rejected.
- `package.version` is SemVer 2.0.0 and describes the *upstream software*, not the manifest.

## Sections

### `[package]`

| Field | Required | Rules |
| --- | --- | --- |
| `id` | yes | See identity rules above. |
| `name` | yes | 1-120 characters; conventionally starts with a capital letter (warning otherwise). |
| `version` | yes | SemVer. `0.0.0` produces a warning. |
| `description` | yes | 1-500 characters, single line. Shown by `nexa search`. |
| `license` | yes | SPDX identifier from Nexa's curated list (below). |
| `homepage` | no | https URL. |
| `source_url` | no | https URL of the upstream repository. |

### Real example: Cardinal

The Nexa package database already includes **Cardinal** — a daemonless Linux OCI container
runtime. Its manifest at `packages/cardinal/cardinal/package.toml`:

```toml
schema = 1

[package]
id = "cardinal"
name = "Cardinal"
version = "2.5.0"
description = "Daemonless Linux OCI container runtime"
license = "Apache-2.0"
homepage = "https://github.com/animesao/cardinal"
source_url = "https://github.com/animesao/cardinal"

[compatibility]
systems = ["x86_64-linux", "aarch64-linux"]
min_nexa = "0.1.2"

[repository]
channel = "testing"

[build]
backend = "nix"
flake = "github:animesao/cardinal/497f53779d4e734fe371ecb495613cb22e5b2df3"
attribute = "cardinal"

[metadata]
maintainer = "animesao <animesao@users.noreply.github.com>"
categories = ["system", "development"]
keywords = ["container", "oci", "runtime", "linux"]
definition_license = "Apache-2.0"
```

Notes:
- **Package ID `cardinal`** — no dots, passes `PackageId` validation (lowercase `a-z0-9-`, no `--`, not reserved).
- **Backend `nix`** — schema 1 supports only `nix`. Nix is required on the target machine.
- **Flake pinned** — full 40-character revision `497f537…`, not a branch or short hash.
- **Channel `testing`** — the package is published to `testing`, not `stable`.

Accepted licences: `0BSD`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `BSL-1.0`, `CC0-1.0`,
`EPL-2.0`, `ISC`, `LGPL-2.1-only`, `LGPL-2.1-or-later`, `LGPL-3.0-only`, `LGPL-3.0-or-later`,
`MIT`, `MPL-2.0`, `OFL-1.1`, `Unlicense`, `Zlib`, `GPL-2.0-only`, `GPL-2.0-or-later`,
`GPL-3.0-only`, `GPL-3.0-or-later`, `AGPL-3.0-only`, `AGPL-3.0-or-later`, `EUPL-1.2`,
`Proprietary`, `LicenseRef-Nexa-Unfree`. Composite expressions (`A OR B`, `A WITH exception`)
are accepted when every identifier is known. The curated list exists so Nexa can reason about
copyleft obligations and unfree redistribution without shipping a full SPDX database.

### `[compatibility]`

| Field | Required | Rules |
| --- | --- | --- |
| `systems` | yes | 1-32 unique Nix system strings, `arch-os` or `arch-os-abi`. |
| `min_nexa` | no | Oldest Nexa release able to install this package. |

A package that lists no system is unusable; the validator rejects it rather than letting the
resolver discover it later.

### `[repository]`

| Field | Required | Rules |
| --- | --- | --- |
| `channel` | yes | `stable`, `testing` or `edge`. |

This is publication *intent*. Which channel a package is actually served on is decided by the
repository index, so a manifest cannot promote itself.

### `[[dependencies]]`

Zero or more tables. At most one entry per `(id, kind)` pair.

| Field | Required | Rules |
| --- | --- | --- |
| `id` | yes | Package id, must differ from `package.id`. |
| `kind` | yes | `runtime`, `build`, `optional` or `conflict`. |
| `version` | no | SemVer requirement, e.g. `>=1.2, <2`. A bare version means "exactly this". |
| `reason` | no | Up to 200 characters, shown by `nexa deps tree`. |

Semantics:

- **`runtime`** - installed together with the package. The resolver walks these edges depth
  first, rejects cycles and orders dependencies before dependants.
- **`build`** - needed to build, not necessarily at runtime. Recorded for auditing and used by
  `nexa-build`; not installed into the profile.
- **`optional`** - an enhancement. Never installed automatically; a user may request it.
- **`conflict`** - must never be installed alongside this package. Checked against both the
  plan and the installed set; a `version` on a conflict is a warning, because conflicts apply
  to the whole package.

### `[build]`

| Field | Required | Rules |
| --- | --- | --- |
| `backend` | no | Only `nix` in schema 1; defaults to `nix`. |
| `flake` | yes | Pinned flake reference (see below). |
| `attribute` | yes | Dot-separated Nix attribute path, e.g. `python3Packages.requests`. |
| `sources` | no | Upstream sources consumed by the build, for audit. |
| `unfree` | no | Set when an unfree licence exception is needed. |
| `locked_inputs` | no | Input name → locked revision, captured at publish time. |

Flake references are one of:

- `github:owner/repo/<40-hex-revision>` (also `gitlab:`, `sourcehut:`),
- `git+https://host/path?rev=<revision>`,
- `tarball+https://host/path#<nix-base32-hash>`,
- `path:/absolute/dir` - **development only**. The validator warns, `nexa-publish` refuses,
  and the resolver rejects it as not reproducible.

**Reproducibility rule.** A package is installable only if its flake carries a pinned
revision *or* the manifest records `locked_inputs`. `nexa resolve` reports
`NotReproducible` otherwise. This is what makes `nexa install` deterministic months later.

Each `[[build.sources]]` entry has `kind` (`git`, `tarball`, `archive`), `url` (https), `hash`
(SRI `sha256-…` or `sha256:…`) and, for git, a full 40-character `rev`.

### `[metadata]`

| Field | Required | Rules |
| --- | --- | --- |
| `maintainer` | yes | Who to contact; free text up to 200 characters. |
| `categories` | no | From the fixed category list; no categories yields a warning. |
| `keywords` | no | Up to 32, no whitespace, compared case-insensitively for duplicates. |
| `definition_license` | no | Licence of the manifest itself. |

Categories: `browser`, `internet`, `development`, `editor`, `graphics`, `multimedia`, `office`,
`games`, `system`, `security`, `science`, `fonts`, `desktop`.

## Errors versus warnings

The validator returns a list of diagnostics, each with a code, a field path, a message and
sometimes a suggestion.

- **Errors** block publication and installation: empty required fields, malformed ids,
  systems or versions, non-https URLs, self-dependencies, duplicate edges, unknown backends,
  unpinned git sources, unknown licences.
- **Warnings** do not block: unconventional display-name capitalisation, `0.0.0` versions,
  missing categories, duplicate keywords, `unfree` set on a permissive licence, a local
  flake path (which is still refused by the resolver and the publisher).

`nexa build lint` prints both, with file positions, and exits non-zero if any error was found.

## Versioning the format

`schema = 1` is the only accepted value. Adding a field that older clients can safely ignore
still requires a schema bump, because unknown fields are errors by design; there is no
"lenient" mode. The migration policy for a future schema is recorded in `DECISIONS.md`.
