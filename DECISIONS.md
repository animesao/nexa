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

## D-018 - TUF is implemented as a verified subset, not a general client

**Decision.** `nexa_security::tuf` implements exactly the four roles Nexa serves (root, targets,
snapshot, timestamp), ed25519 only, one snapshot at a time, no delegations, no consistent-snapshot
hashed filenames. Signature counting, thresholds, key lookup and the promise chain are implemented
against the TUF specification; the parts a client does not exercise are absent rather than stubbed.

**Problem.** A full TUF implementation includes delegated targets, key-type negotiation and
consistent snapshots. Nexa serves one repository format and signs it itself.
**Options.** (a) Adopt a general Rust TUF library; (b) write the whole protocol; (c) implement the
subset the repository format actually uses.
**Chosen.** (c), with the verification order and threshold rules taken from the specification and
tested against a client that rejects tampered chains.
**Rationale.** A dependency that implements features Nexa cannot produce would add attack surface
Nexa cannot test. The subset is small enough to be reviewed and is exercised by 16 signing tests
and the repository/sync suites.
**Rejected.** (a) at this stage: the available libraries each bring their own metadata format and
their own key handling, and adapting the on-disk format to them would change the repository format
mid-flight. (b): hand-rolling delegated targets with no producer is dead code.
**Consequences.** Delegated signing is not available; a single targets role signs every package.
Adding it later is a format change and needs its own RFC.

## D-019 - The first root of trust is never adopted implicitly

**Decision.** `nexa sync` refuses a repository whose root fingerprint has not been pinned with
`nexa repo add --root-key`, unless the user passed `--trust-on-first-use` at registration. A
mismatching pin refuses even with first-use consent.
**Problem.** TUF authenticates updates from a trusted root; it says nothing about which root to
trust the first time. Whatever arrives first is otherwise accepted.
**Options.** (a) Trust on first use by default (what most TUF clients do); (b) require an out-of-band
fingerprint always; (c) require a pin, allow explicit first-use consent as an escape hatch.
**Chosen.** (c).
**Rationale.** The failure mode of (a) is a network attacker at the moment of first sync, and the
user never learns. (b) makes the tool unusable for people who cannot get a fingerprint, who would
then disable the check entirely.
**Rejected.** (a): it makes the entire chain a formality in the one case it matters most.
**Consequences.** Registration without `--root-key` prints a warning saying what the first sync will
refuse and how to fix it. The refusal prints the fingerprint the server presented, so the decision
is informed rather than blocked.

## D-020 - Promotion moves tested bytes; it never rebuilds

**Decision.** `nexa publish promote` copies the `PackageEntry` and the artefact digests from the
source channel's publication record and re-signs. It does not build.
**Problem.** Building during promotion means `stable` can contain something nobody tested in
`testing`, even with identical inputs (a cache miss, a different builder).
**Options.** (a) Rebuild into the target channel; (b) copy the entry; (c) copy and re-verify the
built outputs against the recorded derivation.
**Chosen.** (b) now; (c) when the pipeline runs builds itself.
**Rationale.** The strong claim — *stable is bit-for-bit what testing was* — is only true if
nothing is built again.
**Consequences.** A revoked or withdrawn package must be withdrawn explicitly; promotion cannot
"fix" it.

## D-021 - A published version can never be replaced by different content

**Decision.** Republishing identical bytes for an existing version succeeds and changes nothing.
Publishing different bytes under an existing version is refused (`PublishError::AlreadyPublished`).
Also refused: two channels publishing different bytes for the same manifest path.
**Problem.** Without this rule a compromised targets key can serve new code under a version users
already trust, have pinned in history, and may have verified by hand.
**Options.** (a) Allow replacement, warn; (b) refuse, require a version bump.
**Chosen.** (b).
**Rationale.** Version numbers are how users reason about trust; making them mutable destroys the
only stable identifier a client keeps.
**Consequences.** Every fix ships a new version. A mistaken publication is superseded, not corrected.

## D-022 - `nexa sync` owns network access; every other command reads a verified copy

**Decision.** `search`, `info` and `install` never fetch. They read `paths.registry` if configured
(a local directory) or the live copy a `nexa sync` wrote.
**Problem.** Per-query fetching makes commands slow, makes them fail offline, and spreads TUF
verification across many call sites where one can be forgotten.
**Options.** (a) Fetch on demand with a cache; (b) a mandatory sync step and a read-only cache.
**Chosen.** (b).
**Rationale.** One place performs the update walk, so one place can be tested for the whole
security model. It also makes offline behaviour a design decision rather than a network accident.
**Consequences.** A stale but unexpired copy is used until it expires; then reads refuse and say
`nexa sync` is needed. `nexa repo list` shows age and expiry.

## D-023 - The local copy is swapped with two renames, not written in place

**Decision.** A sync stages a complete copy and swaps it in (`current` ← `staging`, old `current`
becoming `previous`). Before each sync, `Store::recover` restores `previous` if a swap was
interrupted, then removes it.
**Problem.** A sync that fails part-way through writing in place leaves a tree that is neither the
old copy nor the new one.
**Options.** (a) Write in place with a journal; (b) stage and swap; (c) copy the whole tree per sync
keyed by version and switch a symlink.
**Chosen.** (b).
**Rationale.** Two renames are atomic enough on every filesystem Nexa supports, and the recovery
path is one function that can be tested by constructing the exact intermediate state.
**Consequences.** Peak disk use is two copies during a sync; `previous` is removed once the new
copy is live.

## D-024 - NixOS generations are read from NixOS, never tracked by Nexa

**Decision.** `nexa system generations` reads `/nix/var/nix/profiles/system-*-link`, and the active
generation is whatever the `system` symlink resolves to. Rollback delegates to
`nixos-rebuild --rollback switch`.
**Problem.** A rollback that is "real" is the one the bootloader performs. Nexa's SQLite history is
not that.
**Options.** (a) Track Nexa's own generation table; (b) read NixOS's; (c) keep both in sync.
**Chosen.** (b).
**Rationale.** Two records can disagree, and the one that matters at boot is NixOS's. Reading the
symlink also handles `--rollback`, which creates a new generation from an old one.
**Consequences.** `nexa system` requires a real NixOS layout; elsewhere it reports that this is not
a NixOS machine instead of inventing generations.

## D-025 - Nexa does not generate the NixOS configuration it applies

**Decision.** `nexa system rebuild` runs `nixos-rebuild` against the user's `configuration.nix`
after printing Nexa's plan. It never writes `configuration.nix`, never selects a boot entry, never
touches partitions, and requires `services.nexa.allowRebuild = true` plus `--apply`/`--switch`.
**Problem.** A package manager that can write system configuration can silently change services,
users or the bootloader.
**Options.** (a) Generate configuration from `systemPackages`; (b) plan only, delegate execution;
(c) generate and show a diff, then apply.
**Chosen.** (b).
**Rationale.** The NixOS evaluation stays the single author of the system; Nexa's plan is a
cross-check for the user, not an input. (c) still makes Nexa the author of a file the user must own.
**Consequences.** `systemPackages` are validated and planned but not wired into
`environment.systemPackages` automatically; doing so would be (a) again. `nexa system rebuild
--apply` refuses when `nixos-rebuild` is absent rather than pretending to work.

## D-026 - `--offline` reports data age and refuses expired metadata for new work

**Decision.** `nexa sync --offline` prints the copy's age, expiry and `expired` flag and uses no
network. Reading a copy whose metadata expired fails for `search`/`info`/`install` until it is
synced again; the copy is not deleted.
**Problem.** Offline users need their data; silently reusing metadata the repository no longer
vouches for is how a freeze attack succeeds.
**Options.** (a) Refuse all offline reads; (b) allow them indefinitely; (c) allow them until the
signed expiry, then refuse new work but keep reporting.
**Chosen.** (c).
**Rationale.** Expiry is a promise the repository made; honouring it is the difference between a
cache and a stale copy. Reporting stays available because knowing what *was* installed is not a new
security decision.
**Consequences.** A long-offline machine must sync (or be told about `--allow-expired`) before it can
install anything new.

## D-027 - A publication is bound to a build record, not to whatever is on disk

**Decision.** `nexa publish package` refuses to publish unless it can name the build record the
output came from. The record's digest is written into `publication.json`, and the signature covers
the record, not just the manifest.
**Problem.** A manifest and an artifact that are each correct can still describe different builds.
**Options.** (a) Trust the working directory; (b) hash whatever `nix-build` last produced;
(c) require a build record and bind the publication to it.
**Chosen.** (c).
**Rationale.** Rebuilding the same inputs twice on two machines is the only way a repository can
claim reproducibility; without a recorded build, a publish step can only claim "this worked here".
**Consequences.** Publishing from a tree with no recorded build fails with a message naming the
missing record. A rebuild produces a new record and therefore a new publication.

## D-028 - One output per package, and it must be inside the package root

**Decision.** A package declares exactly one output path, and `require_inside()` refuses any output
that is not a descendant of the package's build root.
**Problem.** `nix-build` can produce several outputs, and a manifest that points outside its own
build root can ship arbitrary store paths.
**Options.** (a) Support multiple outputs; (b) one output, path-checked; (c) no check, trust the
publisher.
**Chosen.** (b).
**Rationale.** A repository that can serve any store path is a store path server with extra steps.
The check is cheap and the restriction is one attribute in the descriptor.
**Consequences.** Packages that genuinely need split outputs are not supported yet; this is a
stated limit, not a silent truncation.

## D-029 - `packages/<id>/nexa-package.nix` is a signed TUF target

**Decision.** The per-package descriptor is itself a signed target (`custom.kind =
"nix-descriptor"`), regenerated from the highest published version across all channels whenever a
publication happens.
**Problem.** The NixOS module must resolve a package id to a derivation, and a descriptor fetched
outside the signed metadata could name any derivation.
**Options.** (a) Generate descriptors at sync time on the client; (b) keep them out of the
repository and hand-maintain them; (c) sign them like any other target.
**Chosen.** (c).
**Rationale.** The descriptor is exactly as security-sensitive as the artifact it points at, so it
gets the same treatment: one signature format, one expiry, one rollback rule.
**Consequences.** A descriptor is a single current file per package id, not a history. Old
versions stay reachable through their manifests; the descriptor always names the newest across
channels.

## D-030 - `services.nexa.package` has no default, and `diagnostics` without it throws

**Decision.** The module's `package` option defaults to `null`. Setting `diagnostics = true` while
it is `null` raises a `throw` that says what to set.
**Problem.** This tree builds no `pkgs.nexa`, and a module that installed *something* under the
name `nexa` would be worse than one that asks.
**Options.** (a) Default to a nixpkgs attribute that may not exist; (b) silently skip the install;
(c) throw, with a message that names the fix.
**Chosen.** (c).
**Rationale.** A silently missing CLI turns "diagnostics is on" into a claim that is not true. The
throw only fires when the option is actually used, so a declaration-only machine is unaffected.
**Consequences.** The VM test asserts the CLI is absent, which is the honest state of this tree;
the assertion is also the tripwire for the day a `pkgs.nexa` exists.

## D-031 - Rollback targets a named generation through `nix-env --set`

**Decision.** `nexa system rollback --generation N --apply` points
`/nix/var/nix/profiles/system` at `system-N-link` with `nix-env --profile … --set`, then runs
`nixos-rebuild switch`.
**Problem.** `nixos-rebuild --rollback` only ever steps back one generation, so it cannot honour a
named target, and a rollback that silently goes to the wrong generation is a data-loss class bug.
**Options.** (a) `nixos-rebuild --rollback` and refuse anything but the previous generation;
(b) rewrite the profile symlink directly; (c) `nix-env --set` then `nixos-rebuild switch`.
**Chosen.** (c).
**Rationale.** `nix-env --set` is the supported way to make a profile point at an existing
generation, and letting `nixos-rebuild switch` perform the activation keeps NixOS the only thing
that switches a system. Writing the symlink by hand would be (b): private knowledge of the
profile layout, in a second place.
**Consequences.** Rollback needs both binaries and refuses, naming the missing one, if either is
absent. `allowRebuild = true` gates it exactly like `rebuild`, because switching to an old
generation changes the running system just as much.

## D-032 - A second trait for system package managers, not a widened `PackageBackend`

**Decision.** `nexa-backend` defines `SystemBackend` (search, install, remove, upgrade, verify,
capabilities, health) alongside the unchanged `PackageBackend` (build, realise, profile,
generation).
**Problem.** `PackageBackend` is Nix-shaped: derivations, store paths, generations. apt cannot
implement it without lying, and a trait a backend cannot honestly implement is the wrong trait.
**Options.** (a) widen `PackageBackend` with `Option`-returning methods; (b) one trait per manager;
(c) a second, smaller trait.
**Chosen.** (c).
**Rationale.** (a) moves the failure from compile time to run time, which is precisely what the
existing design tries to avoid. (b) duplicates the safety frame seven times.
**Consequences.** Nix implements the artifact contract and reports through the system contract's
capability vocabulary; Flatpak, Snap and AppImage implement only the system contract. No caller has
to ask which kind of backend it has.

## D-033 - Platforms are detected from evidence, and "unknown" is a value

**Decision.** `/etc/os-release` is read as a declaration; `ID_LIKE` is a fallback only. A manager is
available only when its program exists *and* its version probe succeeds. An unrecognised
distribution is `Distribution::unknown()`, never an error and never "unsupported".
**Problem.** `ID_LIKE=debian` on a machine without apt, a dangling symlink, or a half-removed
package all produce a confident wrong answer if the declaration is trusted.
**Options.** (a) trust `os-release` and `ID_LIKE`; (b) probe only; (c) declaration first, probes as
the authority on availability.
**Chosen.** (c).
**Rationale.** A distribution's name is genuinely useful for naming a variant; its claims about its
family are not evidence about what is installed.
**Consequences.** Detection runs a `--version` per candidate manager. That is a handful of
read-only spawns, and it is what makes `nexa backend list` trustworthy.

## D-034 - Seven managers share one adapter frame driven by a spec table

**Decision.** apt, dnf, pacman, zypper, apk, xbps and portage are the same type (`ManagerBackend`)
driven by a `ManagerSpec` containing argv, dry-run flags, lock files, listing dialect and
capabilities. The safety code lives in `Engine`, once.
**Problem.** Each manager needs the same nine safety properties, and seven independent
implementations is seven places for the sixth copy to get them wrong.
**Options.** (a) one module per manager; (b) a spec table with a shared frame; (c) a trait object per
manager with shared base methods.
**Chosen.** (b).
**Rationale.** What differs is data, and data can be asserted in a table-driven test — every program
a command runs must be declared required, no argument may look like shell syntax, dry run and
rollback are claimed only where they exist. Those tests cover all seven at once.
**Consequences.** Adding an eighth manager is one table entry, and a manager that genuinely needs
different behaviour becomes its own type without disturbing the rest.

## D-035 - Locks are reported, never removed, and a plan never runs anything

**Decision.** `Engine::ensure_unlocked` refuses with `BackendError::Busy` naming the lock file. No
code path deletes, waits on, or bypasses a lock. `PlanOnly` maps to the manager's own dry-run flag,
and is refused where no flag Nexa trusts exists.
**Problem.** Deleting `/var/lib/dpkg/lock-frontend` under a running dpkg corrupts the package
database; inventing a dry run for xbps would report a plan that was never computed.
**Options.** (a) remove stale locks; (b) wait with a timeout; (c) refuse and explain.
**Chosen.** (c).
**Consequences.** A busy manager means the user waits or cancels, which is the only correct action.
xbps does not claim `DryRun`, and `nexa backend info` shows the absence.

## D-036 - A journal, written before the change and removed after it

**Decision.** Before a changing command runs, `nexa-backend-native` writes
`<state dir>/journal/<id>.json` recording the program, argv, packages and time; it removes the note
when the manager exits, whatever the exit status. `nexa doctor` reports surviving notes;
`nexa backend forget <id>` discards one.
**Problem.** A package manager cannot be asked afterwards whether a killed change completed. Debian's
dpkg records it, dnf and zypper have histories; that is a per-manager accident, not a contract.
**Options.** (a) read each manager's own history where it exists; (b) guess from installed state;
(c) record the intent before acting.
**Chosen.** (c), with (a) left as a future enhancement.
**Rationale.** (b) cannot distinguish "installed before" from "installed by the interrupted run",
and asserting an outcome Nexa did not observe is the exact dishonesty this milestone is removing.
**Consequences.** The note records intent only, and `nexa verify` remains the way to learn the
outcome. Writing the note can never fail a change: a bookkeeping failure must not block an install
the user asked for, which is a deliberate trade documented in the module and tested.

## D-037 - Schema 2 variants, with schema 1 read into the schema-2 type

**Decision.** `[[variants]]` describes nexa, nix, native (with a mandatory backend), flatpak, snap
and appimage sources with constraints. Schema 1 remains valid and is read into `ManifestV2`, gaining
one implicit `nexa` variant from `[build]`.
**Problem.** A package is often available several ways on different machines, and the previous
format could only say "Nexa builds it".
**Options.** (a) a new top-level `[sources]` map; (b) variants inside the existing document;
(c) a separate per-distribution manifest file.
**Chosen.** (b).
**Rationale.** One document means one signature and one validation pass, and a variant is exactly
"another way to provide this package" — the same object the resolver already reasons about.
**Consequences.** Selection is a first-class value with rejection reasons. No CLI command calls it
yet; that is the remaining gap.

## D-038 - Selection explains every rejection, in a documented order

**Decision.** `select()` returns the chosen variant plus every rejected candidate with a typed
reason and the joined explanation, applying platform → distribution/version → backend availability →
capability → source presence → user preference → priority → name.
**Problem.** "No variant fits" is useless. A user needs to know that their backend is missing, not
that the package is unsupported.
**Options.** (a) return the first failure; (b) return a summary string; (c) return every rejection
with structure.
**Chosen.** (c).
**Rationale.** The name tie-break also makes selection deterministic, so the same machine and the
same manifest always produce the same answer — which is what makes the explanation reproducible.
**Consequences.** `MissingCapability` names *all* absent capabilities at once, so a user does not fix
one and discover the next.

## D-039 - Nexa never configures a repository or remote on the user's behalf

**Decision.** Flatpak installs only from remotes the user has; with none, the operation is
`Unsupported` with a message saying Nexa will not add Flathub. No command in this milestone adds,
enables or refreshes an apt/dnf/pacman source either.
**Problem.** Silently enabling a third-party remote changes who the user trusts, which is the one
decision a package manager must not make for them.
**Options.** (a) add Flathub automatically on first use; (b) prompt; (c) refuse and explain.
**Chosen.** (c).
**Rationale.** A prompt inside an automated path becomes a default; the honest answer is to make the
user configure the remote with Flatpak's own tools.
**Consequences.** Two tests assert that no `remote-add` argv is ever constructed and that the error
mentions Flathub.

## D-040 - Support statuses are claims about tests, and the matrix is read-only

**Decision.** A status is `Supported` only when a test exercised the real thing. The eight-
distribution container matrix runs the real binary read-only (`platform`, `backend list|info|doctor`)
and asserts detection, discovery, version and capabilities; it installs nothing. Five distributions
are therefore `Partial`.
**Problem.** A CI job that only checks that a program exists proves almost nothing, and a job that
installs packages in eight containers is slow, root-dependent and flaky.
**Options.** (a) call them all Supported once detection passes; (b) read-only matrix; (c) full
install-and-undo on every distribution.
**Chosen.** (b) now, (c) later for the managers that matter.
**Rationale.** (a) is the failure mode the brief names explicitly: no status without tests that
earned it.
**Consequences.** `docs/cross-distribution/platform-support.md` and `nexa backend info --json`'s
`status` field state the same thing, and the document says what would upgrade each row.

## D-041 - A change is confirmed by re-asking the manager, before and after

**Decision.** `nexa_exec::execute` asks the backend what it has immediately before the change and
again immediately after. Only a transition counts as confirmation: nothing → present for an install,
present → nothing for a removal. A manager that exits zero and leaves the machine as it was is
`NotConfirmed`, not success. A manager that exits non-zero but whose change is visible is
`Ambiguous`, not failure.
**Problem.** Package managers exit zero on "already the newest version" and on "nothing to do",
and they print prose rather than structured results. Treating an exit code as an outcome produces a
ledger that claims installs that never happened, which is the failure the brief names explicitly.
**Options.** (a) trust the exit code; (b) ask once, after the change; (c) ask before and after.
**Chosen.** (c).
**Rationale.** (b) cannot distinguish "it appeared because of this run" from "it was already
there", and an install of an already-present package would be recorded as a fresh install —
inventing an event in the audit trail. (a) records the manager's opinion as fact.
**Consequences.** Two extra listing calls per change (one before, one after, one per step). A
manager that cannot be asked at all yields `ambiguous`, never `succeeded`. `ambiguous` exists as a
value in both the operation and the item vocabularies (migration 6) and is what `nexa history`
shows for an outcome the machine did not corroborate.

## D-042 - Ownership comes from the ledger, and `--take-over` is the only way past it

**Decision.** `nexa remove` may remove a package silently only when a *succeeded, non-dry-run*
install operation recorded that same identifier through that same backend. Everything else is
`external`, `previously-installed-now-absent` or `unknown`, and each is refused with its own
sentence until the user passes `--take-over`.
**Problem.** A package manager cannot say who asked for a package. Removing something the user
installed with their own tools undoes a decision Nexa did not make, and guessing from installation
time or origin would be a guess presented as a fact.
**Options.** (a) remove anything the manager lists; (b) remove only Nexa packages and never allow
otherwise; (c) classify from the ledger and require an explicit flag for the rest.
**Chosen.** (c).
**Rationale.** (a) is destructive and silent; (b) leaves a user who removed a package behind Nexa's
back with no way to clean up. An explicit flag is a decision the user makes, once, with the reason
in front of them.
**Consequences.** The ledger is now load-bearing: `operation_items` carries `backend` and `source`
(migration 5), and a row without a backend (written before that migration) can never establish
ownership. Refusals are recorded, so `nexa history` shows what was refused and why.

## D-043 - A capability is claimed only when a code path can reach it

**Decision.** `Capability::Rollback` is withdrawn from dnf and zypper in `ManagerSpec::capabilities_for`.
It is now claimed by `nix` alone. The container matrix asserts that no distribution manager claims it.
**Problem.** The audit recorded that `rollback` was advertised by dnf and zypper while
`SystemBackend` had no rollback method and no spec had a history-listing or undo command. `nexa
backend info --json` therefore promised an undo that no code in Nexa could perform — a capability
claim that was a statement about the managers rather than about Nexa.
**Options.** (a) leave the claim, on the grounds that dnf and zypper *can* do it; (b) implement
rollback for both now; (c) withdraw the claim until the method and its tests exist.
**Chosen.** (c) now, with (b) as the way back.
**Rationale.** The capability table is documented as a claim about what Nexa can do on this machine
(`docs/cross-distribution/backend-api.md`), and it drives decisions — the router refuses an operation
whose capability is missing. A claim nothing can reach is worse than an absent one, because a caller
plans around it. (b) is a real feature with its own failure modes (partial undo, a history id that no
longer exists, a rollback that touches packages Nexa never managed) and deserves its own design
rather than being written to justify a table entry.
**Consequences.** `nexa backend info --json` no longer lists `rollback` for dnf or zypper; the
support table and the testing document say why; `.github/scripts/platform-assert.py` asserts the
absence for every manager; three crate-level tests pin the exact list. The capability returns, with
tests, when an adapter can actually drive `dnf history undo` / `zypper rollback`.

## D-044 - `update` refreshes metadata and `upgrade` changes packages, and neither is the other

**Decision.** `nexa update` refreshes package metadata only: Nexa's verified repository copies
through the existing sync pipeline, and each native manager through its own metadata command
(`apt-get update`, `dnf makecache`, `pacman -Sy`, `zypper refresh`, `apk update`, `xbps-install -S`,
`emerge --sync`). It never installs, removes or upgrades anything, it records no operation, and it
never escalates privilege on its own. `nexa upgrade` is the command that changes installed packages,
and it keeps its explicit scope: a named package, a named backend, or the whole profile.
**Problem.** "Update" is the most over-loaded word in package management. In apt it means "refresh
the index"; in dnf `update` *is* an upgrade; in Flatpak `update` installs newer versions. A single
Nexa command called `update` that did either thing silently would break a user's expectation of the
other, and a command that fanned out across apt, dnf, Nix and Flatpak in one transaction would
either lie about atomicity or lose a successful result when a later source failed.
**Options.** (a) one `nexa update` that refreshes and upgrades; (b) `update` = refresh only, and
`upgrade` = change packages; (c) no `update`, tell users to run each manager's own command.
**Chosen.** (b).
**Rationale.** (a) makes a command whose name is ambiguous perform an irreversible action. (c) is
what the project is trying to stop being. (b) is the only split where the command names say what
happens, and it matches `nexa sync` (which already refreshes *Nexa's* copies) by widening the same
idea to the machine's own managers.
**Consequences.** The command reports one row per source and exits non-zero if any of them failed,
because there is no transaction spanning two managers and pretending there is would hide a
partial success. Sources it deliberately does not refresh (Nix flake inputs, a Flatpak remote,
snapd) are printed as rows with the reason, so "update" never reads as "everything is current". A
`--backend <name>` that Nexa does not know is refused rather than silently refreshing nothing.

## D-045 - Lock contention is judged by what the manager says, not by a file existing

**Decision.** A manager declares the lock files that exist *while it runs*; a file's presence is
contention only for such a manager. apt declares **none**, and judges contention from its own stderr
(`Could not get lock`, `Unable to acquire the dpkg frontend lock`), because dpkg keeps both of its
lock files permanently on an idle Debian machine and guards them with `flock`. Read-only operations —
`list`, `search`, `info`, `verify` — never consult the lock gate at all and are never refused by a
lock a changing operation holds.
**Problem.** The live apt job reported a real install whose outcome was `unknown`, and the cause was
not apt: `/var/lib/dpkg/lock-frontend` exists on an idle `debian:12`, Nexa read its presence as a
running operation, refused to ask apt what it had, and confirmed nothing. A false `Busy` is worse than
a missed one, because it makes the tool refuse work on a healthy machine.
**Options.** (a) keep presence and accept false positives; (b) probe the lock with a kernel `flock`
to see whether anyone holds it; (c) ask the manager, and drop presence-based detection where it is
meaningless.
**Chosen.** (c).
**Rationale.** (b) is the right *mechanism* and was rejected only on a hard constraint: `File::lock`
and `try_lock_exclusive` are Rust 1.89 and this workspace's MSRV is 1.85, so the probe cannot be
written without raising the MSRV for a lock check. (c) is what the manager's own error message is
for, and every manager that matters prints one. pacman's `db.lck` stays a presence check because
pacman creates it while it runs and removes it after; the distinction is per-manager and lives in
`ManagerSpec::lock_in_stderr`.
**Consequences.** `ManagerSpec` gained `lock_in_stderr` (true only for apt); `Engine::run_read` exists
so reads take a different path from changes; the test that asserted "every manager declares lock
files" now asserts that apt declares none and every other manager declares absolute ones, and a new
fake-manager test (`apts_permanent_lock_files_do_not_stop_a_real_install`) writes the real dpkg lock
files and requires the install to proceed. When the
MSRV rises to 1.89, the `flock` probe can be added *in addition* to the stderr check — it is strictly
better evidence — and this decision's rationale for (c) disappears while the rule does not.

## D-047 - A source is a third contract, not a thirteenth capability

**Decision.** Sources get their own trait (`nexa_source::Adapter`) and their own capability enum
(`SourceCapability`), in a new crate. The existing `Capability` enum keeps its twelve values, and no
new source is added to it.
**Problem.** The brief asks for eleven new capabilities (detect/search/info/resolve/list_installed/
install/remove/upgrade/refresh/download/verify). `Capability` already exists and answers a different
question — what a distribution manager can do to this machine. Widening it would either give `apt`
capabilities it cannot honour or make every source look like a package manager.
**Options.** (a) widen `Capability`; (b) one enum for both with a marker; (c) a second enum and a
second trait, joined at the resolver.
**Chosen.** (c).
**Rationale.** (a) breaks every `match` on `Capability` — `nexa-backend-native`, `nexa-router`, the
CLI support table and its `status_tests` — for a gain that is cosmetic. (b) makes "does this manager
support `resolve`" a question with no true answer. (c) keeps the honest question in each vocabulary:
`nexa backend list` still says what a manager does, `nexa source list` says what a source offers, and
the resolver is where they meet.
**Consequences.** A source that only searches cannot claim `install`, and the trait's default
implementations return `Unsupported` rather than doing nothing, so "not claimed" and "tried and
failed" stay distinguishable. The cost is one extra crate to learn; the audit (§4) records the ones
that were considered and rejected.

## D-048 - AUR candidates are untrusted by construction, and the build cannot run as root

**Decision.** Every `aur:` candidate carries `TrustLevel::Untrusted`; no configuration raises it.
`BuildPlan::for_user` returns an error when the user is root, before and regardless of consent.
`makepkg` is invoked as an argument vector with a non-root `user` recorded in the plan.
**Problem.** The AUR is not a binary repository: it is a set of PKGBUILDs that execute on the user's
machine. There is no signature to check, and `makepkg` runs whatever `build()` says.
**Options.** (a) trust the AUR implicitly because "everyone uses it"; (b) treat it as `Community`
because it has maintainers and votes; (c) `Untrusted`, with consent and a review.
**Chosen.** (c).
**Rationale.** (a) and (b) both make Nexa vouch for code nobody verified. Votes measure popularity,
not safety, and a compromised maintainer account keeps its votes.
**Consequences.** `nexa install aur:yay` needs `--allow-untrusted` after a review that names the
fetched sources, the lines that expect root, and any missing or `SKIP`ed checksum. A root build is
refused even *with* consent: consent is about trusting a recipe, and no recipe should run as root.
The build itself is not implemented yet; `docs/sources/status.md` records it as PARTIAL and names
what is missing (clean chroot, the actual `makepkg` run, handing the result to pacman).

## D-049 - A catalogue's trust is derived from evidence, never from its self-description

**Decision.** `trust_of(repository.json)` returns `Unsigned` whenever `trusted_keyids` is empty, even
if `kind = "official"`. Only a non-empty key list promotes a repository to `Official` or
`Community`.
**Problem.** `kind` is a field the repository's author writes. If it alone decided trust, a community
catalogue could become official by editing one string, and the trust prompt would become a formality.
**Options.** (a) trust `kind`; (b) require the user to pin every repository's trust by hand; (c)
derive it from `kind` *and* the presence of a key, which is the thing that makes the claim checkable.
**Chosen.** (c).
**Rationale.** (a) is unsafe. (b) is friction with no security gain: the user cannot verify a
fingerprint any better than Nexa can read a key list, and making them declare trust for the official
catalogue teaches them to answer "yes" without reading.
**Consequences.** `nexa repo add` can show the level before the user accepts, which is informed
consent rather than a warning after the fact. A repository that lists keys but whose index fails
verification is still refused by the existing TUF path; this decision only decides the *level*, not
whether the bytes are authentic. The TUF verification is not yet consulted by the catalogue adapter —
recorded as PARTIAL in the status document.
