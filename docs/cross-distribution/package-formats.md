# Package formats and variants

A package can be provided in more than one way, and a `package.toml` says which ways it has. This
document describes the schema-2 variant model, how a variant is chosen and explained, and how an
older manifest is migrated.

## Backwards compatibility first

Schema 1 is unchanged and still read. A `package.toml` with `schema = 1`, `[build]` and no
`[[variants]]` is a valid manifest and gets one implicit variant, `nexa`, from its `[build]`
section. `Manifest::variants()` answers the same question for both schemas, which is what stops the
two from drifting: a schema-1 file is read *into* the schema-2 type.

Schema 2 is required only to say "this package is also available from apt on Debian". Nothing
existing had to change to allow it.

## The variant model

```toml
schema = 2

[[variants]]
name = "debian"
priority = 10
source = { kind = "native", backend = "apt", package = "firefox-esr" }
requires = { distributions = ["debian", "ubuntu"], min_distro_version = "12", libc = ["glibc"] }

[[variants]]
name = "arch"
source = { kind = "native", backend = "pacman", package = "firefox" }
requires = { distributions = ["arch"], systems = ["x86_64-linux"] }

[[variants]]
name = "fedora"
source = { kind = "native", backend = "dnf", package = "firefox" }
requires = { distributions = ["fedora"], min_distro_version = "40" }

[[variants]]
name = "alpine"
source = { kind = "native", backend = "apk", package = "firefox" }
requires = { distributions = ["alpine"], libc = ["musl"] }

[[variants]]
name = "upstream-nix"
source = { kind = "nix", flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7", attribute = "firefox" }

[[variants]]
name = "flatpak"
source = { kind = "flatpak", id = "org.mozilla.firefox", remote = "flathub" }

[[variants]]
name = "appimage"
source = { kind = "appimage", url = "https://example.invalid/firefox.AppImage", hash = "sha256-…" }
```

| Field | Meaning |
| --- | --- |
| `name` | Stable, unique within the manifest; what an explanation refers to |
| `priority` | Tie-break when several variants fit; higher wins |
| `requires.systems` | `arch-os` strings, as in `compatibility.systems` |
| `requires.distributions` | `os-release` ids |
| `requires.min_distro_version` | Compared as the manager reports it (`12` < `12.1` < `13`), deliberately not SemVer |
| `requires.libc` | `glibc` or `musl` |
| `requires.backends` | Which backends could realise this variant |

Source kinds and what the identifier means:

| `kind` | Identifier | Notes |
| --- | --- | --- |
| `nexa` | — | The schema-1 build path: Nexa builds it and signs it |
| `nix` | `flake` + `attribute` | The flake must be **pinned to a revision**; an unpinned flake reference is refused |
| `native` | `package` + `backend` | The name is in the distribution's own vocabulary, and the backend is mandatory: a name with no manager is meaningless |
| `flatpak` | `id` (+ optional `remote`) | The remote is never assumed |
| `snap` | `id` | |
| `appimage` | `url` + `hash` | The digest is mandatory and the URL must be HTTPS |

## Validation

`variants::validate_variants` returns diagnostics rather than a single error, so a publisher sees
every problem in one pass. The rules that exist because a variant is a *claim about someone else's
machine*:

- at least one variant, from `[[variants]]` or `[build]`;
- names non-empty, bounded, lower-case, unique; identities unique (two variants that resolve to the
  same thing is a mistake, not a preference);
- `native` needs a backend, and the backend must be one of the seven (`NATIVE_BACKENDS`);
- a `native` package name may not look like a flag (`-y`) or a path (`../x`) — it is passed to a
  package manager as an argument;
- `nix` needs a pinned flake reference and an attribute;
- `flatpak` without `remote` is valid but warns: Nexa will refuse to add one at install time;
- `appimage` without a digest or without HTTPS is an error;
- `requires.libc` must be `glibc` or `musl`;
- a schema-2 manifest whose only variants are *not* `nexa` cannot be downgraded to schema 1 — the
  conversion returns `None` rather than silently dropping the other variants.

## Selection, and why the explanation matters

`nexa_resolver::select` takes the candidate variants, the target (`system`, distribution, version,
libc), the facts discovered on this machine (which backends are usable and what they can do), the
capabilities the operation needs, and the user's preferences. It returns either a `Selection`
(`chosen` + every `rejected` variant with its reason + the order of rules applied) or a
`BackendError`.

The order is documented and stable:

1. **platform** — `systems` vs this machine, and `libc`;
2. **distribution and version**;
3. **backend availability** — is the named backend usable here? The reason `discover` gave is
   carried into the explanation;
4. **capability** — the backend may be usable but unable to *verify*, say. Every missing capability
   is named at once;
5. **source presence** — is the package actually in the source (and not already installed, if the
   request requires that);
6. **user preference** — a named variant wins;
7. **manifest priority**;
8. **name** — final tie-break, so two runs on the same data always choose the same variant.

The explanation is a value, not a log line: `Selection::explain()` produces

```
chose variant `debian` (native, backend `apt`)
  rejected:
    arch: distributions did not match
    fedora: `dnf` is not installed
    upstream-nix: backend `nix` cannot install packages on this machine
```

That is what a user needs to understand why their distribution's variant was not used, and it is
what makes "unknown distribution is not unsupported" true in practice: on a distribution with no
named variant, the explanation lists the real reasons (no backend, no package in source) instead of
one vague failure.

## Failing safely

- An unknown backend name in `native` is a validation error, not a silent skip: a typo would
  otherwise select a variant no backend can realise.
- An unpinned flake reference is refused rather than resolved to "whatever is current".
- An `appimage` without a digest is refused: Nexa never downloads an artifact it cannot verify.
- A schema newer than the code is refused with `ManifestError::Schema { found, .. }`, never read as
  if it were the current version.
- `Manifest::read_v2` refuses a schema-1 document that has no `[build]` (there would be nothing to
  migrate from) rather than inventing one.

## What is not implemented

The variant model and the selector are implemented, validated, unit-tested and explained, and
`nexa install`, `nexa upgrade` and `nexa remove` now route through them: a package whose manifest
offers a `native`, `flatpak` or `snap` variant is planned, printed, executed through that manager and
confirmed by re-asking it. See `execution.md`. A package whose only variant is a `[build]` keeps
going to the transaction engine, so the two paths do not overlap.

What is still missing: no live install through a distribution manager is exercised by a test (the
container matrix is read-only, D-040), so the support table's statuses do not change.
