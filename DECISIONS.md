# Decisions

Each entry records a choice that constrains the product, the alternative that was considered,
and why it was rejected. Newest last. Changing a decision means adding an entry that supersedes
the old one; entries are never silently rewritten.

---

## D-001 - Rust 2024, a workspace of crates, no monolithic binary

**Decision.** The implementation is a Cargo workspace with one crate per responsibility
(`nexa-manifest`, `nexa-security`, `nexa-network`, `nexa-repository`, `nexa-backend`,
`nexa-backend-nix`, `nexa-resolver`, `nexa-transaction`, `nexa-profiles`, `nexa-state`) and
separate binaries later. `edition = "2024"`, `rust-version = "1.85"`, pinned toolchain 1.91.0.

**Rejected.** A single crate with modules: it makes the backend boundary advisory rather than
enforced by the compiler, and it makes cyclic dependencies invisible until they are structural.
Also rejected: dynamic linking the core as a `.so`, which buys nothing for a CLI.

**Consequences.** Cross-crate changes need coordination; the crate graph is the architecture
document, and CI can compile and test each layer independently.

---

## D-002 - Dependencies are pinned exactly, and no dependency is added casually

**Decision.** Third-party versions are pinned in `[workspace.dependencies]` with explicit
versions (not `^` ranges). Adding one requires an entry here naming maturity, licence, and why
the standard library is insufficient. Cryptography is delegated to vetted crates
(`ed25519-dalek`, `sha2`); Nexa writes no primitives.

**Rejected.** `cargo add` with default ranges: a patch release of a parser has broken public
APIs before, and a package manager's supply chain should not shift under it.

---

## D-003 - Nix is a backend, not the model

**Decision.** Nexa has its own vocabulary (`PackageBackend`, `StorePath`, `Plan`, `Execution`)
and talks to Nix only through documented CLIs, isolated in `nexa-backend-nix`. The supported
Nix version is pinned (`MIN_NIX_VERSION = 2.19.0`) and experimental features are passed
explicitly on every invocation.

**Rejected.** Reusing Nix's expression language or its derivation format as Nexa's package
format: it would make Nexa a Nix skin rather than an independent package manager and would bind
the format to Nix internals. Also rejected: parsing `nix-instantiate` internals or reading store
database files, which are undocumented and version-specific.

**Consequences.** Nexa must translate manifests into flake installables, and features Nix does
not expose via CLI are unavailable by design rather than by accident.

---

## D-004 - Nexa resolves channel and version selection, not Nix's dependency graph

**Decision.** The resolver picks the best version per package id for a channel and system,
walks Nexa-level `runtime` dependencies depth first, rejects cycles and conflicts, checks
reproducibility, and produces an ordered `Plan`. Actual derivation dependencies are Nix's job.

**Rejected.** Re-implementing a full SAT solver over Nix derivations: it duplicates Nix's
solver, cannot be more correct than the backend, and makes plans enormous. Nexa's contract is
"which package versions do you get", which is the question a user asks.

**Consequences.** A Nexa plan is small, reviewable and stable; reproducibility is enforced at
the flake-pin level (D-006) rather than by re-solving.

---

## D-005 - The state database is a cache; the backend is the truth

**Decision.** `nexa-state` records history, repository registrations, cached metadata and
diagnostics. It is never consulted to answer "what is installed". `nexa-profiles` reconciles
the two and reports drift instead of deleting rows.

**Rejected.** Making SQLite authoritative (as some package managers do): the store and profiles
can change behind Nexa's back (a manual `nix profile` call, a restored snapshot), and a
database that disagrees with reality is worse than no database. Also rejected: no database at
all, which would lose the history and drift detection Nexa exists to provide.

**Consequences.** `nexa doctor --rebuild-state` is always safe, and losing `state.sqlite3`
loses history, not packages.

---

## D-006 - Reproducibility is a precondition, enforced before any build

**Decision.** A package is installable only if its build input is pinned: a flake reference
carrying a revision, or a manifest with `locked_inputs`. `path:` flakes are development-only
and are refused by the resolver and by the publisher.

**Rejected.** "Best effort" pinning with a warning: it makes `nexa install` non-deterministic
weeks later, and the failure mode (different code than what was reviewed) is exactly the one
that matters.

---

## D-007 - Build everything, then mutate the profile once

**Decision.** `nexa-transaction` realises every install/upgrade first, then issues one
`install` call for additions and one `remove` call for removals. An upgrade adds the new store
path and removes the old one in the same transaction.

**Rejected.** Per-package profile mutation (simple but leaves a half-applied profile on
failure), and adding-then-removing across two transactions (a crash in between leaves two
copies of the same application).

**Consequences.** A failed build cannot damage the active generation, which is the MVP
acceptance criterion, and history records a `failed` operation with the exact plan attempted.

---

## D-008 - Trust comes from signatures, not from HTTPS

**Decision.** Repository metadata is TUF-signed with ed25519 over canonical JSON; artefacts are
digest-pinned inside signed metadata. HTTPS is required but is not treated as authenticity.

**Rejected.** "HTTPS is enough": it authenticates the server, not the publisher, and a
compromised mirror or CDN silently becomes a package source.

---

## D-009 - Unknown manifest fields are errors; the schema is versioned

**Decision.** `package.toml` is parsed with `deny_unknown_fields`, and `schema = 1` is required
and checked before anything else. A future field requires a schema bump.

**Rejected.** Lenient parsing with warnings: it lets a typo silently drop a dependency or a
conflict, and lets a newer author ship a manifest whose meaning an older client misreads.

---

## D-010 - User scope never needs root; system scope is always explicit

**Decision.** Every profile is either `User` or `System`. User operations write under the
state directory and never elevate. System operations require an explicit scope and are
restricted to `/nix/var/nix/profiles/system` or `/etc/nexa`; Nexa never runs `sudo` itself and
never edits `configuration.nix`.

**Rejected.** Auto-escalation with a polkit prompt, and rewriting the user's system
configuration: both take decisions away from the user in exactly the situation where mistakes
are hardest to undo.

---

## D-011 - Profile names are validated, paths are explicit

**Decision.** A profile name is 1..=32 characters of `a-z`, `0-9` and `-`, with no path
separators. All paths come from explicit values (`ProfileLayout`), never from the current
working directory.

**Rejected.** Taking a path as the profile argument: it makes `--profile ../../etc` a real
option and makes system-scope checks string comparisons on user input.

---

## D-012 - Item statuses record user-visible outcomes (schema migration 2)

**Decision.** `operation_items.status` uses `pending`, `installed`, `upgraded`, `kept`,
`removed`, `planned`, `failed`. The original build-pipeline vocabulary
(`built`/`verified`/`applied`) is migrated on open.

**Rejected.** Keeping the pipeline vocabulary and mapping it in the CLI: history should say
what the user sees, and a schema migration is cheap while the store is pre-1.0.

---

## D-013 - Unfree and restricted licences are refused by policy by default

**Decision.** `TrustPolicy::check_package` refuses `unfree` packages and restricted licences
(`Proprietary`, `LicenseRef-Nexa-Unfree`) unless `allow_unfree` is set. The refusal is an
error naming the package and the setting, not a silent filter.

**Rejected.** Silent exclusion from search results: a package that exists in the repository
but never installs, with no explanation, is worse than a clear refusal.

---

## D-014 - The GUI waits for a stable API

**Decision.** No Qt/QML front end until the CLI's library surface has stopped changing. The GUI
will consume the same crates, not a separate implementation.

**Rejected.** Building the GUI in parallel to attract users: it doubles the surface that must
stay compatible and would freeze interfaces that are still being discovered.

## D-015 - Exit codes are part of the CLI contract

**Decision.** `0` success, `1` something the user can act on, `2` a malformed command line,
`3` an internal failure (a corrupt or unwritable state database). Argument parsing is done once
in `main`, so a usage error never reports as success and a command failure never reports as
usage.

**Rejected.** "Any non-zero exit is an error" (scripts cannot tell a typo from a broken store);
clap's default `exit(2)` with its own formatting (it bypasses the single error-formatting path).
Also rejected: making every error `EXIT_INTERNAL`. Nearly all failures a user sees - unknown
package, refused licence, failed build, missing backend - are things they can change, so `1`
must be the default and `3` must be justified by the error type.

## D-016 - A missing profile is empty, not broken

**Decision.** `nix profile list` and `nix profile history` exit non-zero for a profile that does
not exist yet, which is the normal state before the first install. The Nix adapter maps exactly
that condition - recognised from the documented message - to "no packages, no generations", and
leaves every other non-zero exit a hard failure.

**Rejected.** Treating any non-zero exit from a listing command as "empty": that turns a broken
store, a permission problem or a bad `nix_binary` into "nothing is installed", which is the
worst possible lie a package manager can tell. Also rejected: creating the profile eagerly just
to make the command succeed (it writes to disk during a read-only operation).

## D-017 - Per-path verification verdicts come from Nix, not the filesystem

**Decision.** `nexa verify` classifies each store path from what `nix store verify` reports on
stderr: a path the command says "does not exist" is `missing`; one it reports as untrusted,
corrupted or hash-mismatched is `corrupt`; every remaining path is `ok` only when the command
exited `0`. Nexa never decides a store path's health by `stat`ing the local filesystem.

**Rejected.** A filesystem probe. It is wrong in both directions: the store may be on another
mount the process cannot see, and a path can be present yet corrupt. It also makes the tests
depend on being able to write to `/nix/store`, which the CI machine cannot do.
