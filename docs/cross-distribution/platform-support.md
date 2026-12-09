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

| Distribution | Manager | Backend | Detection | Native install | Remove | Verify | Upgrade | Real tests | Status |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| NixOS | Nix | `nix` | yes | yes | yes | yes | yes | `nix.yml` VM test; module evaluation; fake-Nix suite; CLI end-to-end | **Supported** |
| Debian 12 | apt/dpkg | `apt` | yes | yes | yes | yes | yes | `Platforms` → `live debian-12 (apt)`; `apt (plan only, no changes)`; `fake_manager` | **Supported** |
| Ubuntu 24.04 | apt/dpkg | `apt` | yes | yes | yes | yes | yes | `Platforms` → `live ubuntu-24.04 (apt)` | **Supported** |
| Fedora 40 | dnf | `dnf` | yes | yes | yes | yes | yes | `Platforms` → `live fedora-40 (dnf)` | **Supported** |
| Arch Linux | pacman | `pacman` | yes | yes | yes | yes | yes | `Platforms` → `live arch (pacman)` | **Supported** |
| openSUSE Tumbleweed | zypper | `zypper` | yes | yes | yes | yes | yes | `Platforms` → `live opensuse-tumbleweed (zypper)` | **Supported** |
| Alpine 3.20 | apk | `apk` | yes | yes | yes | yes | yes | `Platforms` → `live alpine-3.20 (apk)` | **Supported** |
| Void Linux | xbps | `xbps` | yes | argv only | argv only | argv only | argv only | `Platforms` → `void` (read-only probes); `fake_manager` | **Partial** |
| Gentoo | portage | `portage` | yes | argv only | argv only | argv only | argv only | `Platforms` → `gentoo-stage3` (read-only probes); `fake_manager` | **Partial** |
| any (Flatpak installed) | Flatpak | `flatpak` | yes | fake only | fake only | fake only | fake only | Fake-Flatpak argv tests, including "never `remote-add`" | **Partial** |
| any (snapd running) | Snap | `snap` | yes | fake only | fake only | fake only | fake only | Fake-Snap argv tests; no real snapd | **Experimental** |
| any | AppImage | `appimage` | yes | unit only | unit only | unit only | — | Store, integrity and desktop-entry tests; no live publisher | **Partial** |

Anything not in this table is **Unsupported** by definition rather than by omission: there is no
manager Nexa pretends to drive besides the seven above and the three optional integrations.

### What the `live` matrix actually does

The `Platforms` workflow has two matrices and the difference between them is the whole point of the
table above.

**`detect` (every push).** A static musl binary runs *inside* eight real distribution containers and
runs read-only commands: `nexa platform`, `backend list|info|doctor`. This exercises `/etc/os-release`
parsing against that distribution's real file, architecture and libc detection, manager discovery
against the distribution's own `PATH`, the version probe against the real binary, and the capability
table. It installs nothing.

**`live` (manual dispatch only, and it is the only job in this repository that changes a package).**
Inside `debian:12`, `ubuntu:24.04`, `fedora:40`, `archlinux:latest`, `alpine:3.20` and
`opensuse/tumbleweed:latest` it runs, against the real manager:

| Step | Assertion |
| --- | --- |
| `pre` | the manager does not have `hello`; `nexa list` does not claim it; `nexa info` routes to that manager |
| `install` | the dry-run plan names the manager and the manager's own package name and installs nothing; the real install is `confirmed`; `dpkg-query`/`rpm`/`pacman -Q`/`apk info` agrees; `nexa list` reports it; `nexa verify` has no `absent` entry |
| `upgrade` | `nexa update` refreshes that manager's metadata without changing an installed package; `nexa upgrade` on a package that is already newest is **not** reported as `confirmed` (present → present is not a change) |
| `remove` | the removal is `confirmed`; the manager no longer has it; the ledger no longer lists it; `nexa verify` is clean |
| `foreign` | `nexa remove hello` on a package Nexa never installed is refused, and the refusal changes nothing |

It is dispatch-only for a reason that is not about capability: a job that installs a package on every
push is a change to a redistributable image on every push, and a flaky container registry would then
break the build for a reason unrelated to the code. It is a real container, a real manager and a real
package; nothing about it is simulated. `docs/cross-distribution/testing.md` names the run ids.

**Void and Gentoo are Partial, not for want of code**: `ghcr.io/void-linux/void-glibc-full` and
`gentoo/stage3` are the containers the `detect` matrix uses, and a `live` entry for them needs a
package that is safe to install and remove in each (`hello` exists in the Void repository; Gentoo
would build from source, which is a minutes-long compile inside a test). Until that entry exists and
passes, the status stays Partial — the argv is real and tested, the install is not.

## Architectures

| Architecture | Status | Note |
| --- | --- | --- |
| `x86_64` | tested | Every CI job is `x86_64` |
| `aarch64` | tested | `Platforms` → `aarch64 (ubuntu-24.04)` and `aarch64 (debian-12)` build and test natively on `ubuntu-24.04-arm`, and run the static ARM binary inside the container: detection, discovery, capabilities, `backend doctor`, and the whole workspace test suite |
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
