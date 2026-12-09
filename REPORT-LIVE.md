# Nexa 0.2 — live backend validation and release engineering: final report

Branch `arena/dbef1378-nexa`, HEAD **`360112a`**, 465 commits on top of `main`.

There is no Rust, Nix or Docker toolchain in the development sandbox, so **CI is the only authority
for anything below**. Where a claim is verified the run is named; where it is not, the section says
so in the same sentence. The 17 sections are the 17 the brief asks for, in its order, and the
verdict at the end names exactly one of the five words it allows.

---

## 1. Git state

| Fact | Value |
| --- | --- |
| Branch | `arena/dbef1378-nexa` (`origin/arena/dbef1378-nexa`) |
| HEAD | `360112a` — `docs: the 0.2 live-validation report, and the lock decision it rests on` |
| Base | `ea592596` (`main`); PR #2 (`0.1` + cross-distribution foundation) is merged |
| Working tree | clean; nothing uncommitted |
| Commits in this milestone | 465 from `main`, of which ~40 are this phase's work |
| Workflows | `CI`, `Platforms`, `Nix` green; `Release` committed but not yet registered by GitHub (see §12) |

`CI` run **`48122044988`** (fmt, check, test, clippy `-D warnings`) and `Platforms` run
**`48122045156`** (17/17 jobs) are green at `b381f38`; the six `live` jobs are green in the
`workflow_dispatch` run **`48119554752`** at `eafbae8`. `Nix` last ran at `48f214e`; nothing
in this phase touched `nix/**`, and the workflow is path-filtered, so that result stands.

## 2. Architecture audit

`docs/cross-distribution/audit.md` (unchanged, written against `b059a3e`) is the historical input.
What this phase found by driving the code against real managers, and what it changed:

- **The ledger stored the wrong name.** `operation_items` recorded the Nexa id (`nexa-live-test`)
  while every comparison with a manager's listing is in the manager's vocabulary (`hello`). That
  made `verify` report a package Nexa had just installed as absent, and made `nexa remove` refuse to
  remove it as "not Nexa's". Migration `0007_item_identifier.sql` adds
  `operation_items.identifier`; `InstallRecord.package` is `COALESCE(identifier, package_id)`, rows
  written before the migration fall back to the id (correct for every backend that uses one name),
  and `ownership()` no longer accepts the id at all, so the wrong spelling cannot be passed again.
- **Lock detection used presence as evidence.** `/var/lib/dpkg/lock-frontend` and
  `/var/lib/dpkg/lock` exist permanently on Debian and are `flock`-guarded, so an idle dpkg was read
  as a busy one and every apt command was refused. apt now declares no presence-based locks and
  judges contention from its own stderr; read-only operations (`listed`, `searched`, `info`,
  `verify`) go through a new `Engine::run_read` and never touch the lock gate at all (D-045).
- **No CLI command refreshed native metadata.** `nexa sync` covered Nexa's repositories only. The
  brief's P6 distinction had no command for its first half; `nexa update` now exists (D-044).
- **A capability claim with no path.** `rollback` for dnf/zypper was withdrawn earlier (D-043) and
  stays withdrawn; the platform matrix asserts its absence on every manager.

Nothing was rewritten: the variant selector, backend router, journal, state store and Nix path are
the same crates, with the additions above.

## 3. Real lifecycle tests

`Platforms` → `live` matrix. `.github/scripts/live-lifecycle-assert.py` runs five steps inside a real
container for each of:

| Job | Container | Manager |
| --- | --- | --- |
| `live debian-12 (apt)` | `debian:12` | apt/dpkg |
| `live ubuntu-24.04 (apt)` | `ubuntu:24.04` | apt/dpkg |
| `live fedora-40 (dnf)` | `fedora:40` | dnf |
| `live arch (pacman)` | `archlinux:latest` | pacman |
| `live alpine-3.20 (apk)` | `alpine:3.20` | apk |
| `live opensuse-tumbleweed (zypper)` | `opensuse/tumbleweed:latest` | zypper |

| Step | Asserted against the real manager |
| --- | --- |
| `pre` | the manager does not have `hello`; `nexa list` agrees; `nexa info` routes to that manager |
| `install` | the dry-run plan names the manager and the manager's own package name and installs nothing; the real install is `confirmed`; **`dpkg-query`/`rpm -q`/`pacman -Q`/`apk info -e` agrees**; `nexa list` reports it; `nexa verify` has no `absent` row |
| `upgrade` | `nexa update` refreshes that manager's metadata as root without changing an installed package; `nexa upgrade` on an already-newest package is **not** `confirmed` |
| `remove` | the removal is `confirmed`; the manager no longer has it; the ledger no longer lists it; `nexa verify` is clean |
| `foreign` | `nexa remove hello` on a package Nexa never installed is refused, and the refusal changes nothing |

Every assertion reads the manager directly or reads Nexa's JSON; none trusts an exit status. Run
`48119554752` shows all six green. The job is `workflow_dispatch`-only: it changes a distribution's
state on every run, and the brief's isolation rule is satisfied by doing that in a container, not by
doing it silently on the default branch.

## 4. Install/remove implementation

`nexa install|upgrade|remove` → router → `Plan` → privilege check → journal → manager argv →
**re-ask the backend before and after** → ledger. `nexa_exec::execute` concludes from the
*transition*, never the exit code (D-041): present→present is `not confirmed`, absent→present is
`confirmed`, failure-with-change is `ambiguous`, and an unanswerable backend is `ambiguous`. Only
`Confirmed` is recorded as success and only a confirmed, non-dry-run install can establish ownership.

Removal is refused for anything the ledger cannot attribute, with one sentence per classification,
and `--take-over` is the only way past it (D-042). Refusals are recorded, so `history` shows them.

`--json` is one document per command: `{"status", "plan", "outcome"}`; a refused plan prints
`{"plan": …}`. Pinned by `native::tests::json_install_is_one_document_not_two` and
`json_remove_is_one_document_not_two`.

## 5. Ownership

`nexa_state::classify_one` distinguishes `installed-by-nexa`, `external`,
`previously-installed-now-absent` and `unknown`, keyed by `(backend, identifier)`. The nine scenarios
are unit-tested; three are exercised against real managers (`foreign` step: "present but not Nexa's"
and "absent, nothing to remove"; `install`/`remove`: "Nexa's"). Divergence is explained, never
auto-deleted, and a confirmed removal ends the ownership question so a later `verify` is not
surprised by its own history (`still_installed`, `removals()`).

## 6. Recovery

`journal.rs` writes an entry before a change runs and removes it when the manager exits, whatever the
status; a surviving entry means the process died mid-change. `nexa doctor` reports it, `nexa verify`
establishes what actually happened, `nexa backend forget <id>` discards it. The entry never claims an
outcome, the write is atomic (temp+rename), the forget argument cannot be a path, and a journal that
cannot be written never fails a change. `nexa install` settles an interrupted native operation by
asking the backend (`28e8f91`); an ambiguity is recorded as `ambiguous`, never as `recovered`.

## 7. Update vs upgrade

| Command | Does | Does not |
| --- | --- | --- |
| `nexa update` | refreshes Nexa's verified repository copies **and** each available native manager's own metadata | never installs, removes or upgrades; records nothing; never escalates on its own |
| `nexa upgrade <id>` | replaces one package through its backend, confirmed by re-asking | never touches another package |
| `nexa upgrade` (no id) | the profile, through the existing engine, which is Nix's | never spans managers |

One row per source, `refreshed` / `needs-privilege` / `skipped` / `failed`, a non-zero exit when any
source is not current, and sources deliberately not refreshed (Nix flake inputs, a Flatpak remote,
snapd) printed with the reason. No transaction spans two managers, and the partial-success case is
the normal case rather than the exceptional one. Five tests in `apps/nexa-cli/tests/update.rs` plus
`a_metadata_refresh_never_mentions_a_package_or_changes_one`.

## 8. Apps backends

Flatpak, Snap and AppImage are unchanged in behaviour: Flatpak installs only from remotes the user
configured and a test asserts no `remote-add` argv is ever constructed; Snap without snapd is
"unavailable", not broken; AppImage requires HTTPS and an SRI digest and is never run unverified.
They are **not** driven against a live Flatpak, snapd or publisher in this milestone, so they are
`partial`/`experimental` in §15 and the table says why. `nexa update` names them as sources it does
not refresh instead of implying they are current.

## 9. Capability audit

Every `Capability` names the method that reaches it (`method()`) or an explicit `None`, and every
limitation sits where there is something to reach. `rollback` is claimed by `nix` only, and
`.github/scripts/platform-assert.py` asserts its absence for every distribution manager on eight
real distributions. A new test (`a_metadata_refresh_never_mentions_a_package_or_changes_one`) pins
that every manager's refresh command is metadata-wide and never an install/remove/upgrade, because
`nexa update` reaches exactly that command.

## 10. Security audit

Unchanged from `docs/cross-distribution/security.md` and `docs/architecture/security-model.md`, with
three this-milestone additions:

- **structured argv only**, everywhere; a test fails if any constructed argument looks like shell.
- **No escalation on the user's behalf**: `nexa update` reports `needs-privilege` and names `sudo`;
  it does not run it. The live containers are root by being containers, not by Nexa escalating.
- **No repository or remote mutation**, ever: `refresh_metadata` is the only method `update`
  reaches, and its argv is asserted read-only.
- **No secrets in CI**: the `Release` workflow creates no key and signs nothing (§12).

Not re-audited in depth this milestone: TOCTOU around an artifact between digest check and exec,
symlink handling in the AppImage store, and injection through a manager's own format strings. They
were audited previously and are unchanged; this milestone did not re-open them, and the verdict does
not lean on them being perfect.

## 11. ARM64

`Platforms` → `aarch64 (ubuntu-24.04)` and `aarch64 (debian-12)` run on `ubuntu-24.04-arm`:

- a **native** build on the ARM machine (no cross-compilation; the job asserts `uname -m`);
- `cargo test --workspace --all-targets` **on the ARM machine**;
- a static ARM binary run **inside** `ubuntu:24.04` and `debian:12`: detection, discovery, all eleven
  backends, capabilities, `backend doctor`, and the architecture field asserted to be `aarch64`.

Two real bugs were found and fixed here: the runner's glibc is 2.39 and `debian:12`'s is 2.36, so the
mounted binary failed with `GLIBC_2.39 not found` (the job now builds static musl for the container,
as the x86_64 matrix always did), and the probe step had no annotation, so the first failure was a
bare exit code (`68685bf`, `3ac815f`). **No `live` entry installs a package on ARM yet** — the
lifecycle is proven on x86_64 only, and §15 says so.

## 12. Release engineering

`docs/development/release-engineering.md`, `.github/workflows/release.yml` and
`.github/scripts/release-manifest.py`:

- both musl targets built `--locked` with `SOURCE_DATE_EPOCH` from the commit date;
- deterministic `tar` (`--sort=name --owner=0 --mtime=@…`);
- a manifest with per-artifact SHA-256, size, `file` verdict and the artifact's own `--version`;
- a CycloneDX 1.5 SBOM generated from `cargo metadata --locked`;
- a job that refuses to run from a commit that is not on `main`, and refuses `publish=true`.

Nothing is signed and nothing is published: a key in CI configuration is worse than no signature.

**Proven vs unproven, stated separately.** The manifest script has been executed against fake
binaries: it rejects a version mismatch, a short commit, a missing artifact and a dynamically linked
binary, and it records `version_output: null` for an artifact this machine cannot execute rather than
claiming a check it did not perform. Two bugs were found doing that (an SPDX expression iterated
character by character; the static check ran after the manifest was written). The **workflow file has
not been executed by GitHub Actions**: this pipeline registers workflows from the default branch, and
`release.yml` lives on this branch, so it cannot be dispatched yet. The commit that merges to `main`
is what makes it verifiable.

## 13. CI matrix

| Workflow | Job | What it proves | State |
| --- | --- | --- | --- |
| `CI` | `fmt`, `check`, `test`, `clippy -D warnings` | the workspace compiles, all tests pass, no warning | green `48122044988` |
| `CI` | `aarch64 (build and test)` | the suite passes natively on ARM | green |
| `Platforms` | `detect` × 8 | real detection/discovery/capabilities in Debian 12, Ubuntu 24.04, Fedora 40, Arch, openSUSE, Alpine, Void, Gentoo | green |
| `Platforms` | `aarch64` × 2 | the ARM binary runs inside two containers | green |
| `Platforms` | `live` × 6 | real install/verify/update/upgrade/remove/foreign | green `48119554752` |
| `Platforms` | `apt (plan only, no changes)` | fake-manager argv + real apt metadata parsing | green |
| `Nix` | `flake check`, `module-eval`, `vm-test` | the NixOS module evaluates and a machine boots with it | green at `48f214e` (path-filtered) |
| `Release` | `build` | artifacts, digest manifest, SBOM | committed, not yet registered |

No existing test was weakened or replaced by a fake: the fake-manager suite grew, and the two tests
this phase rewrote (`apts_permanent_lock_files_do_not_stop_a_real_install`,
`lock_files_are_absolute_and_only_listed_when_presence_means_contention`) assert *more* than their
predecessors, because the predecessors asserted something false.

## 14. Changed and new files (this phase)

```
crates/nexa-state/migrations/0007_item_identifier.sql      new      the identifier column
crates/nexa-state/src/{history,store,ownership,lib}.rs     changed  OperationItem.identifier, COALESCE, ownership by identifier
crates/nexa-exec/src/{record,execute,confirm}.rs           changed  identifier on every item; unchanged conclusion rules
crates/nexa-transaction/src/engine.rs                      changed  Nix items carry no identifier
crates/nexa-backend-native/src/{manager,engine,adapters}.rs changed apt lock policy, Engine::run_read, lock_in_stderr
crates/nexa-backend-native/tests/fake_manager.rs           changed  the dpkg-lock test replaced by a truer one
apps/nexa-cli/src/commands/update.rs                       new      `nexa update`
apps/nexa-cli/src/commands/sync.rs                         changed  refresh_one, shared by update
apps/nexa-cli/src/{cli,lib}.rs, commands/{mod,backend,list,verify}.rs  changed  the subcommand, statuses, identifier keys
apps/nexa-cli/src/native.rs                                changed  ownership by identifier; failure message from Reported
apps/nexa-cli/tests/update.rs                              new      5 tests
apps/nexa-cli/tests/{native,cli,support/mod}.rs            changed  identifier, both architectures in the fixture
.github/scripts/live-lifecycle-assert.py                   changed  the upgrade step; ledger keyed by identifier
.github/scripts/release-manifest.py                        new      manifest + SBOM
.github/workflows/platforms.yml                            changed  the upgrade step, static ARM binary, annotations
.github/workflows/release.yml                              new      artifacts, digests, SBOM, no publication
docs/cross-distribution/platform-support.md                changed  the brief's 9-column table, per-row test names
docs/cross-distribution/testing.md                         changed  the live matrix, described as it runs
docs/development/release-engineering.md                    new
DECISIONS.md                                               changed  D-044 (update ≠ upgrade), D-045 (locks by evidence)
CHANGELOG.md, ROADMAP.md                                   changed
```

## 15. Known limitations

1. **No live entry for Void (xbps) or Gentoo (portage).** Both run the read-only matrix; Gentoo would
   compile from source inside a test. They are `partial`, not `supported`.
2. **No live lifecycle on aarch64.** ARM executes detection, discovery, capabilities, doctor and the
   whole test suite, but no package is installed there.
3. **Flatpak, Snap and AppImage are still fake-tested only.** No live Flatpak remote, no real snapd,
   no publisher's AppImage.
4. **The `Release` workflow has never run.** It cannot be dispatched until it reaches `main`.
5. **No release artifact is signed or published**; the manifest is signed by a human out of band.
6. **`nexa upgrade` without a package is the profile upgrade**, which is Nix's; it does not upgrade
   the whole system through a distribution manager, deliberately (D-044).
7. **One package per native command**; a plan spanning two backends is refused by design.
8. **Removal is not undoable**; `--take-over` is a decision, not a transaction.
9. **Not re-audited this milestone:** TOCTOU between digest check and exec, AppImage symlink
   handling, manager format-string injection. Unchanged code, previously audited, not re-derived.
10. **The high-level `live` job appears as one `skipped` entry** in `gh run view` output because the
   matrix-expanded jobs are separate; the six real jobs are named individually in §3 and §13.

## 16. Platform matrix

| Platform | Detection | Native install | Remove | Verify | Upgrade | Real tests | Status |
| --- | --- | --- | --- | --- | --- | --- | --- |
| NixOS | yes | yes | yes | yes | yes | `nix.yml` VM test; module-eval cases; fake-Nix suite; CLI end-to-end | **Supported** |
| Debian 12 | yes | yes | yes | yes | yes | `live debian-12 (apt)`; `apt (plan only)`; `fake_manager` | **Supported** |
| Ubuntu 24.04 | yes | yes | yes | yes | yes | `live ubuntu-24.04 (apt)` | **Supported** |
| Fedora 40 | yes | yes | yes | yes | yes | `live fedora-40 (dnf)` | **Supported** |
| Arch Linux | yes | yes | yes | yes | yes | `live arch (pacman)` | **Supported** |
| openSUSE Tumbleweed | yes | yes | yes | yes | yes | `live opensuse-tumbleweed (zypper)` | **Supported** |
| Alpine 3.20 | yes | yes | yes | yes | yes | `live alpine-3.20 (apk)` | **Supported** |
| Void Linux | yes | argv only | argv only | argv only | argv only | `detect` matrix (`void`); `fake_manager` | **Partial** |
| Gentoo | yes | argv only | argv only | argv only | argv only | `detect` matrix (`gentoo-stage3`); `fake_manager` | **Partial** |
| Flatpak (user remote) | yes | fake | fake | fake | fake | fake-Flatpak argv tests | **Partial** |
| Snap (snapd running) | yes | fake | fake | fake | fake | fake-Snap argv tests | **Experimental** |
| AppImage | yes | unit | unit | unit | — | store/integrity/desktop-entry tests | **Partial** |
| any, `aarch64` | yes | not yet | not yet | not yet | not yet | `aarch64` jobs: detection, discovery, doctor, full suite | **Partial** |

## 17. Recommendations for the next milestone

1. **Make the `Release` workflow runnable and run it once.** Merge to `main`, dispatch a dry run at
   `0.2.0-rc.1`, and name the run here; that closes the only "committed but never executed" artifact.
2. **Add `live` entries for Void and Gentoo**, which is what turns two Partial rows into Supported —
   for Gentoo, a binary package from a binhost rather than a compile.
3. **Add one `live` entry on aarch64** (`debian:12` on `ubuntu-24.04-arm`), which is the last gap
   between "ARM executes" and "ARM installs".
4. **Drive Flatpak against a real user-installed remote** in a container with a session bus, or
   state permanently that it is fake-tested.
5. **Re-open the security items this milestone did not re-derive**: TOCTOU between digest and exec,
   AppImage symlinks, manager format strings. Fix before 0.2 final, in that order.
6. **Consider a second `live` step for a package that is genuinely one version behind**, so that
   upgrade-confirmed is proven against a real manager rather than only upgrade-not-confirmed.

## Verdict

The lifecycle the brief asks to prove is proven: five real distribution managers install, list,
verify, refresh, upgrade and remove a real package inside real containers, confirmed against the
manager's own state rather than its exit code, and the ownership rule is exercised against the same
managers. The two ways the previous code could lie to itself — a ledger keyed by the wrong name and
a lock file read as contention — were found by that job and fixed. aarch64 executes, `nexa update`
exists and is not `nexa upgrade`, and the capability table no longer promises anything no method
reaches.

What is not proven, and is named where it belongs: the `Release` workflow has never run; nothing is
signed or published; Flatpak, Snap and AppImage are fake-tested; Void and Gentoo never install in CI;
no package is installed on ARM. Four of the brief's twelve phases are therefore partial in evidence
even though their code is complete.

**LIVE BACKEND VALIDATION READY.**
