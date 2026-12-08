# Platform support

What Nexa claims on each distribution, and the evidence behind each claim.

Statuses are the five documented ones: **Supported**, **Partial**, **Experimental**, **Planned**,
**Unsupported**. The rule that governs this table is in the brief and is taken literally: *nothing
is Supported without a test that exercised it.* "Partial" is the honest word for code that exists
and is unit-tested but has not been driven against the real manager on a machine of that
distribution.

The machine-readable version of the same claim is what `nexa backend info <name> --json` prints in
its `status` field. Both come from one place in the code, so the table cannot drift from the CLI.

## The table

| Distribution | Manager | Backend | Status | Evidence |
| --- | --- | --- | --- | --- |
| NixOS | Nix | `nix` | **Supported** | NixOS VM test in `nix.yml`; module evaluation cases; `nexa-backend-nix` fake-Nix tests; the CLI's end-to-end suite |
| Debian 12, Ubuntu 24.04 | apt/dpkg | `apt` | **Supported** | Real container run of `nexa platform`, `nexa backend list|info|doctor` (`.github/workflows/platforms.yml`); real `apt-cache show` / `dpkg-query` parse check; fake-manager argv tests |
| Fedora 40 | dnf | `dnf` | **Partial** | Real container run of the detection and capability path; fake-manager tests for argv, exit codes and lock handling. No install was performed |
| Arch Linux | pacman | `pacman` | **Partial** | Same as Fedora |
| openSUSE Tumbleweed | zypper | `zypper` | **Partial** | Same as Fedora |
| Alpine 3.20 | apk | `apk` | **Partial** | Same as Fedora |
| Void Linux | xbps | `xbps` | **Partial** | Same as Fedora |
| Gentoo | portage | `portage` | **Partial** | Same as Fedora |
| any (Flatpak installed) | Flatpak | `flatpak` | **Partial** | Fake-Flatpak argv tests, including "never `remote-add`". Not driven against a real Flatpak |
| any (snapd running) | Snap | `snap` | **Experimental** | Fake-Snap argv tests. Snap's own model and the snapd socket are not exercised on a real machine |
| any | AppImage | `appimage` | **Partial** | Unit tests for the store, integrity and desktop-entry path. No end-to-end download against a live publisher |

Anything not in this table is **Unsupported** by definition rather than by omission: there is no
manager Nexa pretends to drive besides the seven above and the three optional integrations.

### Why the container matrix is only "Partial" for five of them

The container job (`Platforms` workflow, `detect` matrix) builds a static musl binary and runs it
*inside* eight real distribution containers. That exercises, on the real machine:

- `/etc/os-release` parsing against that distribution's actual file;
- architecture and libc detection (the binary runs, so the ABI question is answered);
- manager discovery against the distribution's own `PATH`;
- the version probe against the distribution's real manager binary;
- the capability table and `backend doctor` against the real manager.

It deliberately does **not** install or remove anything: `docker run` without root-for-packages, no
package changes, no repository changes, no lock touched. That is why the status is Partial and not
Supported — the argv for `dnf install` was asserted by a fake, not executed against dnf. The `apt`
job is the exception, and only in the read direction: it asserts that `apt-cache show` and
`dpkg-query` output on the runner parse, which is a parser claim, not an install claim.

Making the other five Supported needs a job that really installs a package and then undoes it. That
is planned, not done, and the table says so.

## Architectures

| Architecture | Status | Note |
| --- | --- | --- |
| `x86_64` | tested | Every CI job is `x86_64` |
| `aarch64` | planned | The detection code models it (`Architecture`, `Userland`), and the matrix would run it under `docker --platform`, but no job does yet |
| anything else | unverified | Recognised by `arch.rs` where the name is known; never executed |

There is no universal-binary claim here. A build targets one triple; `platform` prints the triple
it is running on, and `nexa doctor` prints it too, so a wrong-architecture binary is diagnosable
rather than mysterious.

## Init systems

| Init | Status |
| --- | --- |
| systemd | tested (Debian/Ubuntu/Fedora/Arch/openSUSE containers; NixOS VM) |
| OpenRC | detected, tested in unit tests (Alpine container reports it) |
| runit | detected, tested in unit tests (Void container reports it) |
| s6, dinit, sysvinit, upstart, busybox | detected, unit tested |
| none (container, chroot) | tested, with a notice rather than an error |

Nothing Nexa does requires an init system. `nexa platform` reports what it found and says that no
assumption is being made.

## Root, sudo and doas

| Situation | Behaviour |
| --- | --- |
| root | privileged operations allowed |
| non-root with `sudo` or `doas` | the tool is named; Nexa still never escalates on its own |
| non-root without either | a notice that no privileged change is possible, and `PermissionDenied` from any changing operation |
| user-scoped backend (AppImage, Flatpak `--user`) | works without root |

## What is *not* supported

- **Distributions whose manager is not one of the seven.** An unknown distribution is not an
  error: `nexa platform` reports it, lists whatever managers were found, and any of them can be
  driven. What does not exist is a backend for a manager Nexa has no spec for.
- **AUR.** pacman's spec builds packages from the official repositories only. An AUR helper is a
  build-from-source mechanism with its own PKGBUILD execution, and pretending `yay` is `pacman`
  would be a lie about what ran.
- **Third-party Flatpak remotes.** Flatpak installs from remotes the user configured. Nexa does not
  add Flathub or any other remote; that is an explicit decision, and the error message says so.
- **Windows, macOS, BSD.** Out of scope; the crates are `cfg(unix)` and detect Linux specifically.
