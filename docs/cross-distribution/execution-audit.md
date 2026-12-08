# Execution audit: from a selected variant to a package that is actually installed

Written before any change for the *package execution* milestone, against branch head `e884331`.
`audit.md` recorded what the tree looked like *before* cross-distribution support existed; this
document records what it looks like **now**, where the new pieces stop, and exactly what has to
change for `nexa install` to route a real request through a real package manager.

It is an audit of the code as written, not a plan of record. The plan is in the milestone brief;
the decisions it produces land in `DECISIONS.md` as they are made.

## 1. The one-sentence finding

The parts exist and are individually tested — a variant selector with structured rejections, ten
backend adapters, a capability vocabulary, platform detection, a transaction engine, a state
ledger — but **nothing joins them**. `nexa install` still resolves a Nix plan and calls
`nix profile add`, and no command in the CLI calls `nexa_backend::select::select` at all.

A smaller version of the same drift sits in the code: `nexa-platform`'s `BackendId::as_str`
documents itself as "used in JSON, in config and in `--backend`", and no `--backend` flag exists.
The parsers are ready — `BackendId::parse` and `nexa-manifest` both take those names — so the flag
is a gap in the CLI, not in the vocabulary.

## 2. What exists, precisely

### 2.1 The selector (`crates/nexa-backend/src/select.rs`, 905 lines with tests)

| Item | Shape |
| --- | --- |
| Entry point | `select(package, candidates, target, facts, needed, preferences) -> Result<Selection, BackendError>` |
| Input | `Target { system, distribution, distro_version, libc }` |
| Input | `Candidate { name, kind, backend, identifier, priority, systems, distributions, min_distro_version, libc, backends }` |
| Input | `BackendFacts { usable: BTreeMap<String, Capabilities>, unusable: BTreeMap<String, String>, present: BTreeMap<String, Vec<String>> }` |
| Input | `Preferences { prefer_backends, prefer_variants, exclude_backends }` |
| Output | `Selection { chosen: Candidate, rejected: Vec<RejectedCandidate>, considered, order }` + `explain()` |
| Rejections | `Platform`, `Distribution`, `DistroVersion`, `Libc`, `BackendUnavailable`, `MissingCapability`, `NotInSource` |
| Errors | `BackendError::NoVariant { package, backend }`, `BackendError::PlatformMismatch { package, available, explanation }` |
| Rules | 9, in a documented order, exported as `RULES` and asserted by a test |

Properties that matter for the work ahead:

- It is **pure**: no I/O, no process spawns, no clock. Every fact it needs is passed in. That is
  why `nexa info` can explain a choice without touching a package manager, and why the router can
  be tested exhaustively.
- It **does not know about manifests**. `nexa-backend` has no dependency on `nexa-manifest`
  (`crates/nexa-backend/Cargo.toml`), deliberately: the backend contract must not depend on the
  package format. So `Variant → Candidate` must happen in a crate that has both.
- `NotInSource` is only produced when the backend *gave a list and the identifier was not in it*.
  A backend that was never asked cannot produce it. This is the difference between "apt does not
  have `firefox-esr`" and "we did not ask apt".
- `Candidate.backends` is validated against `Candidate.backend`: a variant that requires `dnf`
  but names `apt` is rejected with a message rather than silently ignored.

Two findings that shape the router:

- **The rejections are thrown away on the failure path.** When nothing fits, `select` formats every
  rejection into the `backend` field of `BackendError::NoVariant` as one string. The brief asks the
  router for "rejected alternatives with reasons" as data, so `select` needs an additive sibling
  that returns `Vec<RejectedCandidate>` alongside the error — not a second implementation, and not
  a re-parse of the sentence.
- **`exclude_backends` is checked before the platform check**, although `RULES` documents user
  preference as rule 7. The behaviour is defensible (an excluded backend should never be chosen,
  whatever else is wrong with it) but it contradicts the published order, so either the code or
  the documented order has to move. A test asserts the exclusion message; none asserts its rank.

### 2.2 Manifest → variants (`crates/nexa-manifest/src/manifest.rs`)

- `Manifest::variants()` returns one implicit `nexa` variant for a schema-1 manifest (from
  `[build]`, `backend = "nix"`).
- `Manifest::read_v2(&str)` reads either schema into `ManifestV2`; a schema-1 document must carry
  `[build]`, a schema-2 document must carry `[[variants]]` or `[build]`.
- `ManifestV2::all_variants()` folds `[build]` in as the `nexa` variant when no explicit `nexa`
  variant was written.
- `Variant { name, priority, requires: VariantConstraints { systems, distributions,
  min_distro_version, libc, backends }, source: VariantSource { kind, id, package, backend,
  flake, attribute, remote, url, hash } }`.
- `SourceKindV2::{Nexa, Nix, Native, Flatpak, Snap, Appimage}`, with `as_str()` and `backend()`.

**Gap.** There is no `Variant → Candidate` function anywhere in the tree. Every field `Candidate`
needs is present in `Variant` except `identifier`, which has to be derived per source kind: `id`
or `package` for native, `id` for flatpak/snap, `url` for appimage, `flake#attribute` for
nix/nexa.

### 2.3 The adapters

| Crate | Contract | Backends | What a call actually does |
| --- | --- | --- | --- |
| `nexa-backend-native` | `SystemBackend` | apt, dnf, pacman, zypper, apk, xbps, portage | one `ManagerSpec` table of argv; `Engine::run` spawns it |
| `nexa-backend-apps` | `SystemBackend` | flatpak, snap | `Tool::run`, argv only |
| `nexa-backend-apps` | none (own API) | appimage | `Store::register`, index file in `$XDG_DATA_HOME` |
| `nexa-backend-nix` | `PackageBackend` | nix | `nix build`, `nix profile add/remove/list` |

`SystemBackend` (in `crates/nexa-backend/src/system.rs`) has `name`, `capabilities`, `detect`,
`health_check`, `search`, `info`, `list_installed`, `install`, `remove`, `upgrade`, `verify`,
`refresh_metadata`, plus a provided `require(&[Capability])` that refuses before spawning.

Facts about how they behave, from the code:

- **Native install/remove report `applied` honestly** but do *not* parse the manager's output for
  what changed: `ManagerBackend::install` sets `outcome.installed = request.packages` only when
  `outcome.applied`, and `Engine::change` sets `applied = confirmation.is_confirmed()`. So the
  adapter's word for "installed" is "the manager exited zero", not "the manager said it installed
  this". That is the ambiguity the install path must not paper over.
- **The journal is written by the CLI**, not the adapter: `adapter_with_journal` injects
  `<state dir>/journal`, and `Engine::run_journaled` writes a note before spawning and removes it
  afterwards. Plan mode is never journalled.
- **Dry run exists only where the manager has a real simulation flag** (`--simulate` for apt,
  `--downloadonly` for dnf, `--print` for pacman, `--dry-run` for zypper; none for apk, xbps,
  portage). `argv_for(.., plan = true)` returns `Unsupported` for the rest. `Capability::DryRun`
  is derived from that spec field, so it cannot lie.
- **AppImage is not a `SystemBackend`** and `adapter_with_journal` returns `None` for it, exactly
  as it does for Nix. Its capability list is stated in the CLI (`backends::appimage_capabilities`).
- **Flatpak and Snap are `SystemBackend`s** but `adapter_with_journal` never gives them a journal,
  because they take no part in the native journal. A Flatpak install is not journalled today.

### 2.4 Capabilities

`Capability` has 12 values: `PackageSearch`, `PackageInfo`, `PackageInstall`, `PackageRemove`,
`PackageUpgrade`, `PackageVerification`, `TransactionHistory`, `Rollback`, `RepositoryManagement`,
`OfflineOperations`, `SystemGenerationManagement`, `DryRun`.

`nexa-backend-native::ManagerSpec::capabilities_for(privileged)` withholds the write capabilities
when the process may not escalate, so an unprivileged `nexa install` against apt is refused by
`require` before any process is spawned — and `select` would reject the variant for a missing
capability rather than let the install fail later.

### 2.5 Platform detection (`crates/nexa-platform`)

- `Detector::live().detect() -> PlatformReport { platform: Platform, notices }`.
- `Platform { distribution: Distribution { id, id_like, version_id, codename, pretty_name, family,
  family_source }, architecture, libc, init, systemd, privilege, container, managers, has_os_release }`.
- `Manager { backend: BackendId, tools, unavailable: Option<String> }`, with `available()`.
- `Platform::has_nix()`, `Platform::is_nixos()`, `Platform::system()`, `Platform::notices()`.
- `BackendId` has 11 values and `parse()` accepts aliases (`apt-get`, `dnf5`, `emerge`, …).
- `Privilege { is_root, elevator: Option<Sudo|Doas>, unprivileged_package_management }`.

**Gap for the router.** `PlatformReport` has everything a `Target` needs but nothing converts
`Platform → Target`, and nothing turns the manager list into `BackendFacts`. The capability list a
router wants is `capabilities_for(backend)` in the CLI, which is a *code* claim; the router must
combine it with `manager.available()` from detection, and must not treat "the adapter exists" as
"the manager works here".

### 2.6 The transaction engine and state

`nexa-transaction::Engine::apply(plan, options, sink)` owns the Nix path end to end: it writes an
operation row, records a profile and generation, builds every step, then makes **one** install call
and **one** remove call, then closes the row. `Plan`/`SystemChange::{Install, Keep, Upgrade,
Remove}` are Nix-shaped: a `Step` names a `ResolvedNode` with a store path behind it.

`nexa-state` has 4 migrations and `LATEST_SCHEMA = MIGRATIONS.len()`. `operation_items` has
`(operation_id, position, package_id, version, store_path, action, status, detail)` — **no backend
and no source**. Its `status` vocabulary is `pending, installed, upgraded, kept, removed, planned,
failed` and its `action` vocabulary is `install, remove, upgrade, keep`.

### 2.7 The CLI surface, as it is

| Command | Today |
| --- | --- |
| `search` | registry only; no backend is asked |
| `info` | registry only; prints `[build]`'s flake and attribute |
| `install` | `Resolver::plan` (Nix) → `Engine::apply` |
| `remove` | profile listing → `Plan::removals` → `Engine::apply` |
| `upgrade` | same function as install, `Mode::Upgrade` |
| `list` | Nix profile listing only |
| `verify` | Nix store paths only |
| `doctor` | reports every backend, but the *backend* check is Nix's version floor |
| `backend list/info/doctor/forget` | the read-only view of the same data; `forget` deletes a journal entry by id |

Global flags: `--config --json --profile --verbose`. **There is no `--backend` and no `--variant`
anywhere**, although `BackendId::as_str`'s own doc comment describes `--backend` as a user of the
name.

`Context` constructs exactly one backend, `Box<dyn PackageBackend>` = `NixBackend`, in
`Context::new`, unconditionally. `ctx.system()` is `format!("{}-{}", ARCH, OS)` — the compile-time
triple, not the detected platform. On a machine whose `os-release` disagrees with the binary's
target that string is the right answer for *this binary* but not a detection.

## 3. Gap list, by phase

### Phase 1 — backend router

Nothing exists. Concretely missing:

1. A type that answers "which variant, which backend, which identifier, and why", carrying the
   `Selection` plus the rejected alternatives, the capabilities the operation needs, the warned
   conditions, and the privileges the change will require.
2. `Platform → Target` and `PlatformReport + CLI capabilities → BackendFacts` conversions.
3. `Variant → Candidate` conversion (must live where both crates are visible: `nexa-resolver`
   depends on `nexa-manifest` and `nexa-backend`, so it is the natural home; `nexa-cli` also has
   both).
4. Manifest loading for an id from the registry — `LocalRegistry::resolve(id, channel, system,
   allow_fallback)` and `LocalRegistry::manifest(&entry)` exist and are the trust-checked path.
5. `--backend` / `--variant` flags and their mapping onto `Preferences` and onto the "nothing
   else may be chosen" strictness.
6. **A structural error when nothing fits.** `select` returns `NoVariant`/`PlatformMismatch` with
   an explanation string; the router needs the typed rejections *and* must be forbidden from
   falling back to Nix. Today `install` falls back to Nix unconditionally, i.e. always.

Design constraint: the router must not reimplement the selector. It calls `select()` once and
wraps the result.

### Phase 2 — `nexa install` through the router

Missing: everything after the choice. There is no code that:

- takes a `Selection` and produces the backend's `SystemRequest`;
- shows an install plan before executing it (the Nix plan is shown; a native plan is not);
- answers `Confirmation::PlanOnly` versus `Confirmed` from `--dry-run` and from the user's consent;
- records an operation with the backend and the identifier per item;
- keeps "success" from being recorded before the backend confirms it.

The adapters' own contract already refuses to claim more than it saw (`applied` = exit zero,
`installed` = the packages asked for). The install path must record exactly that and no more, and
must treat "backend finished but the manager printed a warning we did not parse" as ambiguous
rather than successful.

### Phase 3 — `nexa remove` and ownership

Missing: any notion of who installed a package. `operation_items` has no backend column, so a
package that apt installed and Nexa recorded cannot be told apart from one the user installed with
`apt install` before Nexa existed. Wire format change → migration `0005`.

The three-way classification the brief asks for (`installed-by-nexa`, `external`, `unknown`) is
derivable: `installed-by-nexa` = a `remove`-able item in a *succeeded* `install` operation for
this backend and identifier, `external` = present in the manager's listing with no such record,
`previously-installed-now-absent` = recorded as installed by Nexa but no longer in the listing.
Only the first may be removed by `nexa remove` without a separate explicit action.

### Phase 4 — search / info / list

Missing: any backend in `search` and `info`; any backend label in `list`. The brief's rule is that
a missing capability produces *no rows*, not synthetic ones: `capabilities_for(backend)` already
says which backends can search, and `search()` already refuses without `PackageSearch`.

### Phase 5 — verify and recovery

`verify` is Nix-only and reports three states (`ok`, `corrupt`, `missing`). The brief asks for six
distinguishable states across backends, doctor showing open operations, `backend forget` keeping
its meaning, no timeout-based auto-deletion, and no automatic repeat of irreversible operations.
Today `Context::recover_interrupted` closes a `running` row on *every* invocation, which is right
(promptly, without a timeout), but it marked it `recovered` without reconciling against the
backend, and did not distinguish "the manager finished before the crash" from "it did not start".

**Partly resolved.** `native::reconcile_recovered` now asks the backend, once per backend, for every
interrupted *native* install or removal, and closes the row with what it finds: `succeeded` /
`failed` / `ambiguous`, with `recovered` kept only where the backend could not be asked. Two tests
cover the two cases that used to be indistinguishable. Still open: Nix operations, which are left to
`nexa verify`; the six-state `verify`; and `doctor` showing open operations.

### Phase 6 — update vs upgrade

`nexa upgrade` re-resolves everything in the profile through Nix. There is no metadata-only
`update`, no per-backend upgrade, and no partial-success model, so a multi-manager upgrade must
not be attempted as one transaction until that model exists.

### Phase 7 — real integration tests

`.github/workflows/platforms.yml` runs the real binary **read-only** in eight distribution
containers and asserts detection, discovery, version and capabilities. The `apt` job asserts that
real `apt-cache show` and `dpkg-query` output parses. Nothing installs anything, which is exactly
why six rows of `platform-support.md` say Partial.

### Phase 8 — rollback per backend

`Capability::Rollback` was claimed by `nix`, `dnf` and `zypper`. **No adapter implemented a
rollback:** `SystemBackend` had no `rollback` method and `ManagerSpec` had no undo command, so the
claim had no code behind it. The brief's instruction to "re-check the already-claimed dnf/zypper
capabilities" was therefore not optional.

**Resolved (D-043).** The claim is withdrawn for both managers rather than implemented:
`Capability::Rollback` is now claimed by `nix` alone, which is the only backend with an operation
behind it (`nexa rollback`, Nix generations). Research settled the two cases differently from what
the claim implied — dnf has `dnf history undo <id>` and `dnf history rollback <id>`, but zypper has
no rollback command at all: undoing a zypper transaction means restoring a btrfs snapshot through
snapper, which is not what `Capability::Rollback` means ("undo a change"). A capability the router
can gate on must be something the adapter can perform, so the honest state is: no distribution
manager claims it, three tests and the container matrix pin that, and the capability returns with
an adapter method, a recorded history/undo argv and tests that prove it — a real feature with its
own failure modes (a history id that no longer exists, an undo that removes packages Nexa never
managed), not a table entry written to justify itself.

### Phase 9 — aarch64

`Architecture` models aarch64 and the container matrix could run it under `docker --platform`,
but no job does. Every CI job is x86_64. Nothing may be called tested on aarch64 on this basis.

### Phase 10 — messages, JSON, docs

The documents are, on the whole, honest already: `platform-support.md` states that the five
read-only rows are Partial because nothing installs, and `D-037` records that "No CLI command calls
it [the selector] yet". What phase 10 has to add is not corrections but the new contract: the
router's JSON, the ownership states, and the statuses that real installs earn. §1 notes one stale
sentence in a doc comment; phase 1 adds the `--backend` flag it alludes to, so the comment becomes
true rather than being deleted.

## 4. Risks this audit changes the plan for

1. **Two forms of "install" in one binary.** The Nix path builds store paths and mutates a profile
   with one atomic call; a native path asks a manager to install named packages. They must share
   consent, planning, journal and history, and must not share a `Plan`. Forcing a `SystemChange`
   to describe an apt install would be a lie about store paths; the router needs its own
   execution value.
2. **"Success" is a weaker claim natively.** `nix profile add` can be verified by listing the
   profile afterwards (the engine does exactly that). apt/dnf/pacman only offer exit codes and
   human output; the honest post-condition is "re-list and look for the package", which is what
   `verify` and the install path will do rather than trusting the exit code.
3. **The journal is per-CLI, not per-adapter.** A Flatpak install is not journalled today, so a
   crash during one leaves no note. Either the journal moves down a layer or the app backends get
   their own; that is a decision, not an implementation detail.
4. **`Context` holds one backend.** Every command reads `ctx.backend()`. The router needs the
   *set*; adding it without breaking the Nix path means `Context` gains an accessor, not a
   rewrite.
5. **The ledger cannot answer "who installed this".** Migration `0005` is unavoidable before
   `nexa remove` can be safe against third-party packages. It is additive and testable.
6. **Nix must remain a router target, and NixOS must remain special.** The brief forbids falling
   back to Nix; it does not forbid choosing it. On NixOS the existing Nix integration stays the
   answer, and the selector must be able to say so.

## 5. What this audit does not change

The `PackageBackend` contract, the `SystemBackend` contract, the manifest schema, the 9 selection
rules, the capability vocabulary, the container matrix's honesty rules, and the NixOS module, its
24 evaluation cases and its VM test. Everything above is additive.
