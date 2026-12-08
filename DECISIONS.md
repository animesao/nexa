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
