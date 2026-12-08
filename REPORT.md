# Nexa 0.2 — cross-distribution Linux support: work report

Branch `arena/dbef1378-nexa`, 172 commits on top of `425f1c6` (`main`; PR #1, the 0.1 checkpoint,
is already merged).
This report replaces the earlier 0.1 checkpoint report; the phase-by-phase evidence for 0.1 lives in
the git history and in `docs/rfcs/001`–`010`.

There is no Rust or Nix toolchain in the development sandbox, so **CI is the only authority for every
claim below**. Where something is verified, the run is named. Where it is not, the section says so.

---

## 1. Scope, as given

Turn Nexa from a Nix/NixOS-oriented manager into a cross-distribution Linux package manager with a
distribution-independent core and modular backend adapters — without breaking or replacing each
distribution's native package management. Twelve phases: audit; portable core; platform detection;
native backends; Nix on ordinary distros; manifest variants; optional integrations; a portable CLI;
safety and transactions; UX; testing; documentation; and this release-readiness verdict.

The priority order in the brief was explicit, and it is the order the work was done in: portable
core → platform detection → Nix on ordinary distributions → APT → DNF → Pacman → Zypper → APK →
XBPS → Portage → Flatpak → Snap → AppImage.

## 2. What exists now, by crate

| Crate | State | Lines |
| --- | --- | --- |
| `nexa-platform` (new, member) | detection: `os_release`, `distro`, `arch`, `libc`, `init`, `privilege`, `discover`, `command`, `detect`, `platform` | ~1 300 |
| `nexa-backend` (extended) | `SystemBackend`, `Capability`/`Capabilities`, `SystemPackage`, `SystemRequest`, `SystemOutcome`, `HealthReport`, the rejection vocabulary in `select.rs` | +~1 400 |
| `nexa-backend-native` (new, member) | apt, dnf, pacman, zypper, apk, xbps, portage: `engine`, `manager`, `adapters`, `output`, `journal` | ~2 200 |
| `nexa-backend-apps` (new, member) | Flatpak, Snap, AppImage: `run`, `flatpak`, `snap`, `appimage` | ~1 100 |
| `nexa-manifest` (extended) | schema 2 `[[variants]]`, `variants.rs` validation, schema 1 → 2 migration | +~700 |
| `nexa-resolver` (extended) | variant selection with typed rejections and explanations | +~700 |
| `nexa-cli` (extended) | `nexa platform`, `nexa backend list|info|doctor|forget`, richer `nexa doctor`, journal wiring | +~900 |

The workspace is now 17 library crates plus the CLI, 547 tests, ~40 700 lines of Rust.

The audit that preceded the work (`docs/cross-distribution/audit.md`) is unchanged: it is the record
of what the tree looked like at `b059a3e` and what each Nix assumption cost, and it is the input to
the design rather than a description of the result.

## 3. Verification status

| Workflow | Run | Result |
| --- | --- | --- |
| `CI` — fmt, check, test, clippy `-D warnings` | `48017257123` | **success** |
| `Platforms` — 8 distributions + apt job | `48017257277` | **success** |
| `Nix` — syntax, module evaluation (24 cases), VM test | `47988682493` | **success** |

`Platforms` is the new workflow, and it went green for the first time at `ecc1048`; the runs above are
the latest, at HEAD `531018a`. `Nix` is path-filtered to `nix/**`, and nothing in this stretch touched that directory,
so its last run stands.

Every job in `Platforms` passed individually: Debian 12, Ubuntu 24.04, Fedora 40, Arch,
openSUSE Tumbleweed, Alpine 3.20, Void, Gentoo stage3, and `apt (plan only, no changes)`.

## 4. Phase 0 — audit

`docs/cross-distribution/audit.md`, written against `b059a3e`. It enumerates every dependency on
Nix/NixOS, systemd, root, bash, a particular filesystem layout and a particular CPU, and what each
one costs. Nothing was removed from it when the code changed; it is a historical input, and it says so
in its own first paragraph.

## 5. Phase 1 — a portable core

Three new crates and two extended ones, with no empty crates and no stubs:

- `nexa-platform` — everything that answers "what machine is this".
- `nexa-backend-native` — the seven native managers.
- `nexa-backend-apps` — Flatpak, Snap, AppImage.
- `nexa-backend` gained the second trait and the capability vocabulary; the existing
  `PackageBackend` was **not** touched.
- `nexa-installer` in the brief corresponds to `nexa-transaction` + `nexa-profiles`, which already
  existed; they were adapted (nothing to do in this stretch) rather than duplicated, and the brief's
  "adapted to existing crate naming" instruction is why no `nexa-installer` crate exists.

The dependency rule still holds: the CLI knows about everything, a backend knows about nothing above
itself. `nexa-platform` is a leaf and has no dependency on any backend.

## 6. Phase 2 — platform detection

Implemented and tested. The two rules are stated in the crate's module documentation and enforced in
code:

1. **Observed facts beat declared ones.** `/etc/os-release` is a declaration; `ID_LIKE` is a
   fallback. A manager is available only when its program exists *and* its version probe succeeds.
2. **Unknown is a value, not an error.** `Distribution::unknown()` exists; an unrecognised
   distribution is reported, with its discovered managers, and any of them can be driven.

Covered by `FakeSys` unit tests for: no `/etc/os-release`; Debian with a musl userland; a container; a
chroot; WSL; no init; no system manager; non-root without `sudo`; and Nix installed on Ubuntu (Nix
present, NixOS absent, and the notice says so). Covered on real machines by the eight-distribution
container matrix.

## 7. Phase 3 — native backends

Seven managers, one adapter frame, one spec table. The safety properties are stated and tested once
rather than per manager: argv-only spawning (a test fails if anything looks like shell syntax), lock
files reported as `Busy` and never removed (a test asserts the lock still exists), privilege checked
before spawning, dry run only where a real flag exists (xbps does not claim one), timeouts,
`LC_ALL=C`, stdin from `/dev/null`, and structured errors.

Per-manager argv and exit-code behaviour is asserted against real `/bin/sh` fakes in
`crates/nexa-backend-native/tests/fake_manager.rs`.

**Status: apt `supported`.** The other six are `partial`: the container matrix runs them for real but
installs nothing, so the install argv is asserted by a fake rather than executed. That distinction is
the whole reason the support table exists.

## 8. Phase 4 — Nix on ordinary Linux

The Nix backend was already independent of NixOS; what was missing was *detection* that says so.
`nexa platform` on Ubuntu with Nix installed reports Nix as an available manager, `is_nixos()` false,
and the notice "this is not NixOS; Nix, when installed here, is used as an ordinary package manager
and is not required". Multi-user and single-user installations are distinguished by what the backend
can do, not by a separate code path. `nix/modules/nexa.nix` remains separate and optional.

Nix's `rollback` (profile generations) and dnf's/zypper's `rollback` (transaction history) are two
different capabilities that happen to share a name; a test asserts that exactly `nix`, `dnf` and
`zypper` claim the capability, and `nexa backend info` prints them per backend. They are never
presented as one mechanism.

## 9. Phase 5 — manifest variants

Schema 2 adds `[[variants]]` with `nexa`, `nix`, `native`, `flatpak`, `snap` and `appimage` sources,
and constraints on systems, distributions, minimum distribution version, libc and backends. Schema 1
is unchanged and is read into the schema-2 type, so existing manifests keep working, and a schema-2
manifest whose only variants are not `nexa` cannot be silently downgraded.

Selection (`nexa_resolver::select`) applies a documented rule order and returns **every** rejected
candidate with a typed reason; `Selection::explain()` renders it. `MissingCapability` names all absent
capabilities at once.

**Gap, stated plainly:** no CLI command calls the selector. `nexa install` still resolves through the
Nix backend and the repository.

## 10. Phase 6 — optional integrations

Flatpak, Snap and AppImage in `nexa-backend-apps`, none of them required, all of them reporting
unavailability as a fact rather than an error. The enforced rule is that **Nexa never configures a
third party on the user's behalf**: with no Flatpak remote the operation fails with a message saying
Nexa will not add Flathub, and two tests assert that no `remote-add` argv is ever constructed. Snap
without snapd is "unavailable, not broken". AppImage requires an HTTPS URL and an SRI digest at
validation time.

All three are tested against `/bin/sh` fakes; none has been driven against a live installation.

## 11. Phase 7 — portable CLI

`nexa platform [detect|backends|capabilities]` and `nexa backend list|info|doctor|forget`, all with
`--json`, are new; every pre-existing command is unchanged, including its exit codes. The CLI honours
XDG directories, separates state from cache, works without root, names `sudo` or `doas` without ever
escalating, and assumes no systemd, bash, shell, desktop environment, session bus or NetworkManager.
A real bug was found and fixed here: a *missing default* config file was treated as an explicit one,
so `nexa platform` failed on a machine that had never been configured.

`x86_64` is what every job runs. `aarch64` is modelled in `arch.rs` and is marked **planned**; there
is no universal-binary claim anywhere.

## 12. Phase 8 — safety, transactions and recovery

- No shell interpolation anywhere in the native or apps crates, enforced by a test.
- Lock files are detected and reported, never removed or bypassed.
- Repositories and remotes are never mutated: Flatpak never gets `remote-add`, and no command in
  this milestone adds or refreshes an apt/dnf/pacman source.
- No backend switch mid-transaction: a `SystemRequest` names one backend's packages and one adapter
  executes it.
- System installs require `Confirmation::Confirmed`; `PlanOnly` maps to a real dry run or is refused.
- **Interruption handling and a recovery journal (new this stretch).** `journal.rs` writes what a
  change is about to run before it runs and removes the note when the manager exits, whatever the
  exit status. A surviving note means the process died mid-change; `nexa doctor` reports it with what
  was started, `nexa verify` establishes what actually happened, and `nexa backend forget <id>`
  discards the note. The entry never claims an outcome, the write is atomic (temp file + rename), the
  `forget` argument cannot be a path, and a journal that cannot be written never fails a change.
- Artifact integrity and the TUF model are untouched; AppImage digests are mandatory.
- Native references from remote manifests are distrusted in two ways: the backend must be one of the
  seven known ones, and the package name is used verbatim in that manager's vocabulary with no
  second indirection and no path or flag shapes.
- Nexa distinguishes what it installed from what a manager installed, and never claims control it
  lacks — the table in `docs/cross-distribution/security.md` states each case.

## 13. Phases 9–12 — UX, testing, documentation, verdict

**UX (phase 9).** Existing commands unchanged; three new command groups; `nexa backend info` prints
`status` using the same five-word vocabulary as the support table, so the CLI cannot claim more than
the document does. The JSON contracts are covered by integration tests and parsed by the container
matrix on eight distributions. No breaking CLI contract was introduced, and none needed a migration.

**Testing (phase 10).** 547 tests across five levels: unit, fake-executable integration, CLI end to
end through the real binary, the eight-distribution container matrix with a statically linked musl
binary, and the NixOS VM. The matrix asserts exact values (the expected backend is available, reports
a version, claims the three capabilities it must, and does not claim `rollback`) rather than mere
presence. Everything unverified is marked `partial`, `experimental`, `planned` or "unverified" in
`docs/cross-distribution/platform-support.md`; nothing is called Supported on the strength of a test
that only checked argument vectors.

**Documentation (phase 11).** `docs/cross-distribution/`: `audit.md`, `architecture.md`,
`platform-support.md`, `backend-api.md`, `package-formats.md`, `security.md`, `testing.md`,
`installation.md`. Plus RFC 011, decisions D-032 … D-040, and updates to `README.md`, `ROADMAP.md`,
`CHANGELOG.md`, `apps/nexa-cli/README.md`, `docs/architecture/overview.md`,
`docs/development/workflow.md`, the RFC index, and per-crate READMEs for the three new crates.

### The gaps, without softening

1. **No CLI command selects a variant.** The selector is implemented, tested and explains itself;
   `nexa install` does not call it. A user still cannot say "install firefox, however this machine
   can".
2. **No native backend installs a package in CI.** That is why five distributions are `partial`.
3. **Flatpak, Snap and AppImage are tested against fakes**, not live installations.
4. **aarch64 is never executed.**
5. **`rollback` is advertised for dnf and zypper but no CLI path drives it.**
6. **Release packaging still does not exist**: no `pkgs.nexa`, nothing published.
7. Pre-existing 0.1 gaps are unchanged: no multi-repository merge, no HTTPS publish flow, no real
   `nixos-rebuild switch` inside the VM test, no delegated targets.

## Verdict

**CROSS-DISTRO FOUNDATION READY.**

The foundation the brief asked for exists and is verified: a distribution-independent core, honest
platform detection on eight real distributions, two backend families behind two contracts, seven
native adapters and three optional integrations sharing one safety-checked frame, a backwards-
compatible variant model with a selector that explains itself, a recovery journal for interrupted
changes, and a support table whose every row points at a test. `CI` and `Platforms` are green.

It is **not** "NEXA 0.2 READY", and one part of this verdict has since changed: `nexa install`,
`nexa upgrade` and `nexa remove` now route through the variant selector and perform the change
through the manager, with the plan printed first and the outcome confirmed by re-asking the backend
(see `REPORT-EXECUTION.md`, D-041, D-042). What has *not* changed is the evidence behind the support
table: no CI job installs a package with a live distribution manager, so the statuses stand as they
are. Calling that "supported" would be precisely the half-done work the brief forbids disguising as
support.
