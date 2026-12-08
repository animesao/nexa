# Cross-distribution architecture

How Nexa is put together after the 0.2 cross-distribution milestone, and — more usefully — *why*
each boundary is where it is.

The audit (`audit.md`) describes the tree as it was before this work. This file describes the tree
as it is, and names the assumptions each layer is allowed to make.

## The shape

```
                       ┌──────────────────────────────┐
                       │           nexa-cli           │
                       │ platform · backend · doctor  │
                       └───────────────┬──────────────┘
             ┌──────────────┬──────────┴─────────┬──────────────────┐
             │              │                    │                  │
    ┌────────▼───────┐ ┌────▼──────────┐ ┌───────▼────────┐ ┌───────▼────────┐
    │ nexa-platform  │ │ nexa-backend  │ │ nexa-backend-  │ │ nexa-backend-  │
    │ detection      │ │ the contract  │ │      nix       │ │     native     │
    └────────────────┘ └────┬──────────┘ └────────────────┘ └────────────────┘
                            │                        ┌────────────────────────┐
                   ┌────────▼─────────┐              │   nexa-backend-apps    │
                   │ everything above │              │ flatpak · snap · appimage│
                   │   0.2 was built  │              └────────────────────────┘
                   └──────────────────┘
```

Two backend families, both behind traits in `nexa-backend`, and one crate that answers "what
machine is this" without assuming an answer.

## Three contracts, not one

The failure mode this milestone had to avoid was making the existing `PackageBackend` trait pretend
to describe apt. It cannot: it has `build`, `realise`, `DerivationSpec`, `StorePath`. So there are
three contracts, each with a different scope, and a backend implements the ones it can honestly
implement.

| Trait | Where | Scope | Implemented by |
| --- | --- | --- | --- |
| `PackageBackend` | `nexa-backend/src/behaviour.rs` | Build artifacts, realise derivations, manage Nix profiles and generations. | `nexa-backend-nix` |
| `SystemBackend` | `nexa-backend/src/system.rs` | Search, install, remove, upgrade *a distribution's own packages*; say what else it can and cannot do. | `nexa-backend-native`, `nexa-backend-apps` |
| `PackageSource` | `nexa-resolver` / `nexa-repository` | Where a manifest comes from and what is verified. | unchanged |

`nexa platform` and `nexa backend` never conflate them: `nexa backend info nix` reports the Nix
backend's capabilities through its own table, and (this is the point) Nix's `rollback` and apt's
absence of one are separate facts, never a shared "generations" abstraction.

## `nexa-platform`: detection without assumptions

Everything in this crate answers "what machine am I on?" and nothing else. It is a pure read: no
root, no writes, no `systemctl`, no assumption that `/bin/bash` exists.

- **`os_release.rs`** — parses `/etc/os-release` as key/value with quotes, comments and CRLF, and
  never fails on a malformed line: a partial declaration is still a declaration.
- **`distro.rs`** — `Distribution` has an `Option` id and version, and `unknown()` exists. An
  unrecognised distribution is *not* an error and *not* unsupported; it is a distribution whose id
  Nexa does not have a name for, which the backends then handle on the evidence of the tools that
  are actually installed.
- **`arch.rs` / `libc.rs`** — `CpuArch` × `Userland` → the triple (`x86_64-linux-gnu`,
  `aarch64-linux-musl`, …). Userland is read from the ELF interpreter in `/proc/self/maps`, so a
  musl machine is recognised as one.
- **`init.rs`** — nine managed init systems plus `Other` and `None`, and a separate
  `SystemdAvailability { system, user }` because a container typically has the user session bus
  without a system manager and WSL can have the reverse.
- **`privilege.rs`** — root, `sudo` vs `doas` (sudo preferred, documented), and whether the user can
  manage packages *without* elevation, which is the observable version of "you are in the right
  group".
- **`discover.rs`** — the heart of the "observed beats declared" rule. Each backend is a `Spec`:
  required programs (primary first), which one answers `--version`, and aliases (`dnf5`, `rpm`,
  `xbps-install`). A manager is available only when its program exists **and** its version probe
  succeeds; a dangling symlink or a half-removed package is reported as unavailable with the reason.
- **`command.rs`** — `Probe`, a read-only runner with a search-path list. This exists so tests can
  drive fakes without mutating the process `PATH` (which is global and races between tests).
- **`detect.rs`** — assembles a `Platform` from a `Sys` implementation, and is the only place that
  turns facts into notices. `Detector::live()` reads the real machine; the tests substitute a
  `FakeSys` for every case worth naming: no `/etc/os-release`, a chroot, WSL, a container, no init,
  no system manager, non-root without sudo.

`Platform::available_system_managers()` excludes AppImage on purpose. AppImage is a manager for
which Nexa *is* the implementation and needs no tool, so it is available on every machine;
including it would make "this system has a package manager" always true and the corresponding
notice unreachable.

## `nexa-backend-native`: one frame, seven vocabularies

Seven managers (apt, dnf, pacman, zypper, apk, xbps, portage) share one adapter type,
`ManagerBackend`, and one execution frame, `Engine`. What differs between distributions is data — a
`ManagerSpec` with the argv for install/remove/upgrade/list/search/info/verify/refresh, the dry-run
flags, the lock files, the listing dialect, and the capability list. What is the same is written
once:

1. **No shell, ever.** Arguments are `Vec<String>` from the first line to `spawn`. There is no
   `sh -c` in the crate; `manager::Spec` has a test that fails if any program name or argument
   looks like shell syntax.
2. **Locks are reported, never taken or removed.** `Engine::lock_holder` checks the spec's lock
   files and `ensure_unlocked` refuses with `BackendError::Busy` naming the file. A test asserts the
   lock still exists afterwards. This is the difference between "Nexa handles a busy manager" and
   "Nexa breaks dpkg".
3. **Privilege is checked before anything runs.** A changing operation without privilege is
   `PermissionDenied`, with the command to run instead.
4. **Dry run maps to the manager's own flag**, or is refused. xbps has no simulation mode Nexa
   trusts, so `XBPS` does not claim `DryRun` and a plan on xbps is `Unsupported` rather than a
   fiction.
5. **Timeouts and non-interactive environment.** `DEBIAN_FRONTEND=noninteractive`, `LC_ALL=C`, stdin
   from `/dev/null`, and a per-command timeout.
6. **A recovery journal** (`journal.rs`). Before a changing command runs, the engine writes what it
   is about to do to `<state dir>/journal/<id>.json`, and removes that note when the manager exits,
   whatever the exit status. A note that survives means the process died mid-change. The entry
   records what was *started* and never claims an outcome: whether the packages landed is a question
   for `nexa verify`, which asks the manager. Writing the note can never fail a change — a
   bookkeeping failure must not stop an install the user asked for.
7. **Structured errors.** Non-zero exits become `CommandFailed` with the tail of stderr; the
   manager's own lock complaints are recognised and still reported as `Busy`, because the user's
   next step is the same either way.

`ManagerSpec::required` is not decoration: `discover`, `health_check` and the tests all read it, and
a test fails if a command runs a program that is not listed there, or if a listed program is never
used. That is how `apt-cache` being required became a deliberate statement rather than an accident.

## `nexa-backend-apps`: the optional integrations

Flatpak, Snap and AppImage, in one crate, with one rule: **Nexa never configures a third party on
the user's behalf.**

- Flatpak installs from a remote the user already configured. If there is no remote, the answer is
  `Unsupported` explaining that Nexa "will not add Flathub", not a helpful `remote-add`.
- Snap reports "snapd is not running" as an unavailable backend, which is the normal state on many
  distributions, not a Nexa failure.
- AppImage needs no system tool; Nexa is the manager, and the store lives in the user's home.
- `run.rs` holds the `Tool` abstraction (search-path resolution, version probe, argv-only spawn)
  shared by all three, and a test asserts the argv of each real invocation.

## What each layer is allowed to assume

| Layer | May assume | Must not assume |
| --- | --- | --- |
| `nexa-platform` | Files can be read from `/etc` and `/proc`; `$PATH` exists | systemd, bash, root, a known distribution |
| `nexa-backend` | — (pure contract and data) | any manager's existence |
| `nexa-backend-native` | the spec's programs exist when `detect` said so | that the manager has a lock file, a dry run, or a history |
| `nexa-backend-apps` | `/bin/sh` for the *tests* only | Flatpak/Snap/AppImage being installed |
| `nexa-cli` | XDG directories, `$HOME` | a desktop, a session bus, a package source being configured |

## Where the seams are still visible

Stated because a document that only lists strengths is a sales document:

- **No distribution manager can roll back.** dnf and zypper have their own transaction histories and
  an undo command, but `SystemBackend` has no rollback method and Nexa reads no manager history, so
  no adapter claims `rollback` (D-043). `nexa rollback` is Nix generations only; undoing an apt or
  dnf change is a user's own `dnf history undo` for now.
- **`nexa install` still means the Nix backend.** Native backends are reachable through
  `nexa backend` (list, info, doctor, forget) and through their own library API; wiring a native
  backend into the existing `install`/`remove` command surface needs the variant-selection
  milestone's CLI work and is not done.
- **Variant selection exists in `nexa-resolver`, not in a command.** `select()` with its rejection
  reasons is implemented, explained and tested; no command calls it yet.
