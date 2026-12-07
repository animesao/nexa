# RFC-002 - The `package.toml` format

**Status:** accepted · implemented in `nexa-manifest`, `schemas/package.schema.json`

## Problem

A package definition must be expressive enough for a real distribution, verifiable without
executing anything, and stable for decades. Most formats fail one of those: they are either
code (requiring evaluation to know what a package is), or so thin that packaging knowledge
leaks into repositories.

## Design

TOML, because it is readable, diff-friendly, and has a strict parser with no implicit typing
surprises. One `package.toml` per package version. Sections:

- `[package]` - identity (`id`, immutable), display data, SemVer version, SPDX licence.
- `[compatibility]` - target systems, minimum Nexa version.
- `[repository]` - intended channel (intent, not authority).
- `[[dependencies]]` - typed edges: `runtime`, `build`, `optional`, `conflict`.
- `[build]` - a pinned flake reference plus attribute path; no scripts.
- `[metadata]` - maintainer, categories, keywords.

Rules: `schema = 1` mandatory and checked first; unknown fields are errors; every URL is
`https`; ids are a restricted alphabet with reserved names; `build` carries a pinned revision
or `locked_inputs`.

## Why data and not code

A package manager must be able to answer "what will this install, and where does it come
from?" without running untrusted code. A `build.sh` (AUR) or a recipe DSL (overlays) cannot be
answered statically. Everything a package needs to say here fits in typed fields, because the
build itself is delegated to a pinned Nix attribute.

## Rejected alternatives

- **YAML/JSON.** YAML's implicit typing and JSON's comment-free verbosity are both wrong for a
  file humans review in pull requests.
- **Embedding Nix expressions.** Ties the format to Nix (contradicting RFC-001) and makes
  validation require evaluation.
- **A single `dependencies` table keyed by kind.** Reads worse in review, and loses ordering.
- **Optional/unknown fields tolerated.** A typo in a conflict entry would silently vanish;
  silent semantic loss is the failure mode that matters most here.

## Consequences

Adding a field is a schema bump. The JSON Schema is published for editors and CI, and a test
keeps it in step with the validator.
