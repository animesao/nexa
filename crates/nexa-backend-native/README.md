# nexa-backend-native

Adapters for the package manager a distribution already ships: **apt+dpkg, dnf (and dnf5), pacman,
zypper, apk, xbps, portage**.

## The shape

```
ManagerSpec (data: argv, dry-run flags, lock files, listing dialect, capabilities)
        │
     Engine (the frame: spawn, timeouts, privilege, locks, journal, errors)
        │
 ManagerBackend (implements nexa_backend::SystemBackend: parsing and outcomes)
```

Seven managers fit in one crate because what differs between them is *data*. Adding an eighth is one
entry in `manager.rs`.

## The safety properties, stated once

1. **No shell.** Arguments are `Vec<String>` from the manifest-independent layer to `spawn`. There is
   no `sh -c` in this crate, and a test fails if any program or argument looks like shell syntax.
2. **Locks are reported, never taken or removed.** `ensure_unlocked` refuses with `BackendError::Busy`
   naming the file. A test asserts the lock still exists afterwards.
3. **Privilege is checked before spawning**, with the command to re-run under `sudo`.
4. **Dry run maps to the manager's own flag**, or is refused: xbps does not claim `DryRun` because it
   has no simulation mode Nexa trusts.
5. **A recovery journal** (`journal.rs`): what is about to run is recorded before it runs and removed
   when the manager exits, whatever the exit status. A surviving note means an interruption. It
   records intent, never an outcome, and writing it can never fail a change.
6. **Timeouts, `LC_ALL=C`, stdin from `/dev/null`,** and structured errors carrying exit codes and
   the tail of stderr.

## What this crate does not do

It does not decide *whether* to install something, does not choose between backends, does not read
manifests, and does not touch a lock file, a repository configuration or a manager's own database
outside the manager's own commands. AUR is deliberately absent: pacman's spec covers the official
repositories, and an AUR helper is a build-from-source mechanism with a different trust model.

## Status per manager

See `docs/cross-distribution/platform-support.md`. `apt` is `supported`; the rest are `partial`
because the CI matrix runs the real binary inside each distribution but installs nothing.
