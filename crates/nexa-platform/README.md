# nexa-platform

Answers **what machine am I on?** without assuming an answer.

- `os_release.rs` — `/etc/os-release` as a declaration: quotes, comments, CRLF, malformed lines.
- `distro.rs` — `Distribution` (id and version are `Option`s) and `DistroFamily`. A distribution Nexa
  does not recognise is `unknown()`, not an error and not "unsupported".
- `arch.rs`, `libc.rs` — `CpuArch` × `Userland` → the triple (`x86_64-linux-gnu`,
  `aarch64-linux-musl`), with userland read from the ELF interpreter in `/proc/self/maps`.
- `init.rs` — nine managed init systems plus `Other` and `None`, and `SystemdAvailability` as a
  `{ system, user }` pair, because the two differ in containers and under WSL.
- `privilege.rs` — root, `sudo` vs `doas`, and whether packages can be managed without elevation.
- `discover.rs` — the manager probes: required programs, which one answers `--version`, and aliases.
  A manager is available only when its program exists **and** its version probe succeeds.
- `command.rs` — `Probe`, a read-only runner with an explicit search-path list, so tests never
  mutate the process `PATH`.
- `detect.rs` — assembles a `Platform` from a `Sys` implementation and turns facts into notices.
- `platform.rs` — the `Platform` type, `Privilege`, `Elevator`, `ContainerKind`.

## What this crate does not do

It does not run a package manager, does not need root, does not write anything, and does not assume
systemd, bash, a desktop or a known distribution. It reads `/etc/os-release`,
`/etc/lsb-release`, `/proc/self/maps`, `/proc/1/comm` and `/etc/init.d`, and runs `--version`.

## The two rules

1. **Observed facts beat declared ones.** `ID_LIKE=debian` does not mean apt is installed; a probe
   does.
2. **Unknown is a value, not an error.** A container with no init, a chroot with no manager, a
   distribution with no `/etc/os-release`: each produces a platform with that field empty, and a
   notice explaining what it means.
