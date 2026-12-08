# RFC 011 — Cross-distribution support

- **Status:** accepted and implemented
- **Affects:** `nexa-platform` (new), `nexa-backend` (new trait), `nexa-backend-native` (new),
  `nexa-backend-apps` (new), `nexa-manifest` (schema 2), `nexa-resolver` (variant selection),
  `nexa-cli` (`platform`, `backend`), CI
- **Decision records:** D-032 … D-040

## Problem

Nexa was a Nix/NixOS package manager. Everything from the backend trait to the CLI assumed a store
path, a flake, a profile generation and a systemd host. On a Debian machine Nexa could do nothing
except say so.

The obvious response — "add an apt backend" — is the wrong one, because it would put a second,
incompatible set of assumptions into a trait that already leaks Nix. The milestone's real question
is: *what is the smallest honest contract a distribution's own package manager can satisfy, and what
must Nexa know about the machine before it may try?*

## Design

### 1. A second trait, not a widened one

`PackageBackend` stays exactly as it is: the artifact contract (build, realise, profile,
generation). A new `SystemBackend` covers what apt, dnf, pacman, zypper, apk, xbps and portage can
all do: search, install, remove, upgrade, verify, and *declare what else they can and cannot do*.
Nix implements the first (and can also be reported through the second's capability table); Flatpak,
Snap and AppImage implement only the second.

Rejected alternative: one trait with `Option`-returning methods. Rejected because a trait whose
methods half-apply is how a caller ends up calling `build` on apt and getting a runtime error
instead of a compile-time one.

### 2. Detection before decision

`nexa-platform` answers "what machine is this" with no assumptions: `os-release` parsing, arch and
libc from the ELF interpreter, nine init systems plus none, root/sudo/doas, and discovery of each
manager by probing its programs.

The rule that shaped it: **observed facts beat declared ones.** `ID_LIKE=debian` does not mean apt
is installed; a probe does. An unknown distribution is a value (`Distribution::unknown()`), not an
error and not "unsupported".

### 3. One frame, seven vocabularies

The seven native managers differ only in data — argv, lock files, listing dialect, capabilities,
available dry run — so they share one adapter type driven by a `ManagerSpec` table. The frame owns
the safety properties once: argv-only spawning, lock detection without removal, privilege checks
before spawning, timeouts, structured errors, and a recovery journal.

Rejected alternative: one module per manager. Rejected because it duplicates the safety code seven
times, and the sixth copy is where the bug lives.

### 4. Variants in the manifest

Schema 2 adds `[[variants]]`: a package can be provided by Nexa's own build, by a Nix flake, by a
distribution's package, by Flatpak, by Snap or as an AppImage, each with constraints (systems,
distributions, minimum version, libc, backends). Schema 1 remains valid and is read into the schema-2
type, so nothing existing breaks.

Selection produces a *value* that explains itself: the chosen variant plus every rejected one with
its reason, in a documented rule order. "Unknown distribution" then reads as a list of real reasons
("no backend", "not in source") rather than one vague failure.

### 5. Optional integrations stay optional

Flatpak, Snap and AppImage are in their own crate and are never required. The rule enforced in code
and in tests: **Nexa never configures a third party on the user's behalf.** With no Flatpak remote,
the answer is an error that says Nexa will not add Flathub — not a helpful `remote-add`.

### 6. Honest recovery

A package manager cannot be asked "did the change you were killed in finish?". So Nexa writes what
it is about to run to a journal before it starts and removes the note when the manager exits. A
surviving note means an interruption. The entry records what was **started**, never an outcome, and
writing it can never fail a change: a bookkeeping failure must not block an install the user asked
for. `nexa verify` is what establishes what actually happened.

### 7. Evidence, not claims

A support status is a claim about tests, so the statuses and the tests were designed together:
`Supported` requires a test that exercised the real thing; the eight-distribution container matrix
runs the real binary and asserts detection, discovery and capabilities — and it is explicitly *not*
enough for anything but apt, because it installs nothing. Five distributions are therefore
`Partial`, and the document says why.

## Migration

- Schema 1 manifests keep working; `schema = 2` is needed only to declare other variants.
- Existing CLI commands are unchanged. `nexa platform` and `nexa backend` are new commands; no
  existing command's output or exit codes changed.
- `--config` still must name an existing file; a *missing default* config is now not an error (this
  was a bug: the default path was being treated as explicit, so a fresh machine could not run
  `nexa platform`).
- `rollback` is claimed only by `nix`, and a test asserts that list. (This RFC originally also listed
  `dnf` and `zypper`, on the strength of their own undo commands. No adapter can drive one, so the
  claim was withdrawn; see D-043.)

## Consequences

**Good.** Nexa runs on eight distributions, detects honestly, and can drive seven native managers
plus three optional integrations through one safety-checked frame. Every claim in the support table
points at a test.

**Costs, stated plainly.** The CLI's `install`/`remove` still go through the Nix backend; variant
selection is implemented but no command calls it, so a user cannot yet say "install firefox, however
this machine can". The container matrix proves detection and not installation. Flatpak and Snap are
tested against fakes. These are the remaining gaps, and `REPORT.md` lists them with the same
directness.
