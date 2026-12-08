# Testing

What is actually verified, at which level, and — the part that matters — what each test would catch
and what it would not.

## The levels

| Level | Where | What it proves |
| --- | --- | --- |
| Unit | `#[cfg(test)]` in every module | pure logic: parsing, detection from a fake `Sys`, argv construction, capability maths |
| Fake-executable integration | `crates/nexa-backend-native/tests/fake_manager.rs`, `crates/nexa-backend-apps/tests/fake_apps.rs` | the adapter drives real processes: argv, exit-code handling, lock detection |
| CLI end to end | `apps/nexa-cli/tests/*.rs` | the real binary, real config/state directories, real JSON output |
| Container matrix | `.github/workflows/platforms.yml` (`detect`) | detection, discovery and the capability table on eight real distributions |
| Real-metadata job | `.github/workflows/platforms.yml` (`apt`) | the parser reads what a real apt and dpkg actually print |
| NixOS VM | `.github/workflows/nix.yml` | the module evaluates and a machine boots with the module applied |

Nothing here is a mock passed off as an integration test: the fakes are `/bin/sh` scripts that are
really executed, and the container jobs really run the binary on the distribution.

## Detection

`nexa-platform` tests build a `Platform` from a `FakeSys`, which is the only way to test a chroot
from a dev machine. The cases worth naming:

- a distribution with no `/etc/os-release` at all → `Distribution::unknown()`, a notice, **not** an
  error;
- Debian with a musl userspace → recognised, `x86_64-linux-musl`, with a notice;
- Alpine with apk → musl detected from the ELF interpreter in `/proc/self/maps`;
- a container → the container notice, and no assumption of a system manager;
- a chroot → the "locks may belong to another system" notice;
- WSL → the "services are managed by the Windows host" notice;
- no init → a notice that *nothing Nexa does needs one*;
- no system manager (only AppImage) → the notice fires, which required
  `Platform::available_system_managers()` to exist, because AppImage is always available;
- non-root without sudo/doas → a notice that no privileged change is possible;
- Nix installed on Ubuntu → `has_nix()` true, `is_nixos()` false, and the notice says so.

Discovery is tested against a temporary directory standing in for `/`:

- a working tool is reported with the version parsed from its real banner;
- `false` as a fake `apk` → present but unusable, with the exit status in the reason;
- a renamed binary (`dnf5`) is found through its alias and reported under the alias;
- a version answered by a *secondary* tool (`xbps-query`, not `xbps-install`) is still reported.

## Adapters

`fake_manager.rs` installs `/bin/sh` scripts named `apt-get`, `dpkg`, `dpkg-query`, `apt-cache` in a
temp directory and points `EngineConfig::search_paths` at it. Each script records its argv
NUL-separated — not line-separated, because `dpkg-query -f` takes a format string containing literal
tabs and newlines, and a line-oriented log would split one argument into two and fail the assertion
for the wrong reason. What is asserted:

- the exact argv of `dpkg-query -W -f=…` and of `apt-cache search …`;
- listing output is parsed and removed packages are dropped;
- a non-zero exit becomes `CommandFailed` with the exit code and the tail of stderr;
- a lock file is detected as `Busy`, and the lock is still there afterwards;
- an unprivileged change is `PermissionDenied` before anything is spawned;
- a plan on a manager with no dry run is `Unsupported`;
- a timeout produces `Timeout`.

`fake_apps.rs` does the same for Flatpak and Snap, and adds:

- a plan runs **nothing**;
- install uses the user's existing remote and never constructs `remote-add`;
- no configured remote → `Unsupported` mentioning "will not add Flathub";
- snap without snapd → unusable but not broken;
- a missing tool → `NotInstalled`.

Both fake installers write to a temporary name and rename into place. Writing an executable directly
leaves a window in which another test thread forks while the file is open for writing, and the child
fails to `exec` it with `ETXTBSY`; that was a real flake, observed in CI, and the rename is the fix.

## The recovery journal

Unit tests cover the properties that matter: a finished run leaves nothing; an unfinished run is
reported with what it was doing and *not* with what it achieved; a plan is recorded as a plan; a
corrupt entry is a reported problem rather than a silent skip; `forget` refuses a path-shaped id and
an empty one; an unwritable journal directory does not fail the change; three changes started in
the same second get three distinct ids.

The CLI test drives the whole path through the real binary: write an entry the way the engine
writes it, run `nexa doctor --json` and find the warning, try to forget a guessed id (refused, entry
still there), forget the real id, and confirm the diagnosis is clean afterwards.

## The container matrix

Eight distributions: Debian 12, Ubuntu 24.04, Fedora 40, Arch, openSUSE Tumbleweed, Alpine 3.20,
Void, Gentoo stage3. Each job:

1. builds a **statically linked musl** binary (`x86_64-unknown-linux-musl`). This is essential and
   was learned the hard way: a glibc build only runs where glibc is at least as new as the runner's,
   so Debian 12 and Void refused it outright and Alpine had no glibc at all;
2. runs it inside the distribution's own image, through `docker run`;
3. asserts with `.github/scripts/platform-assert.py`:
   - `/etc/os-release` was found, and an architecture was detected;
   - all eleven backends are listed exactly once;
   - the expected backend is available **and reports a version**;
   - it claims at least `package_install`, `package_remove`, `package_search`;
   - it does not claim `rollback` unless it is dnf or zypper;
4. runs `nexa backend doctor <backend> --json` and requires the real manager's health check to name
   the backend.

The assertions live in a Python file rather than in a `run:` block because a workflow file with
`${{ }}` and nested quotes is a quoting minefield, and a shell one-liner inside YAML is not a place
to put logic.

The `apt` job is separate and read-only: it runs the fake-manager tests, then asks the real apt for
`apt-cache show bash` and the real dpkg for its listing, and asserts that `nexa backend info apt`
reports `supported`, is available, claims install/remove and does not claim rollback.

**What the matrix would not catch:** a manager whose `install` arguments are wrong. Nothing is
installed. That is why five distributions are Partial, not Supported.

## What is deliberately not tested, and why

| Not tested | Reason |
| --- | --- |
| an actual `dnf install` in a container | would need root in the container and would modify the image; planned, not done |
| a real Flatpak install | would require a running session bus and a multi-hundred-MB download |
| a real AppImage download | would depend on a live publisher; the store path is unit-tested |
| `pacman` with an AUR helper | out of scope: the spec is the official repositories |
| `nixos-rebuild switch` inside the VM | the VM test boots and inspects; a switch needs a real store and a lot of time |
| aarch64 anywhere | no job runs it; the code models it and the docs say "planned" |

None of these is marked Supported in `platform-support.md`, which is the point: the table and the
tests are meant to be readable against each other.

## Gates

`CI` runs `rustfmt --check`, `cargo check`, `cargo test` and `cargo clippy` with `-D warnings` across
the workspace. `Nix` runs `nix flake check`, the module evaluation cases and the VM test. `Platforms`
runs the matrix above. The `Platforms` workflow deliberately does **not** set `-D warnings` for the
build: failing a distribution job because of a lint warning would report a package-manager problem
that does not exist, and `CI` already owns warning strictness.
