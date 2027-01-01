# Installation

How to get Nexa running on a distribution that is not NixOS — and what it can and cannot do once it
is there.

## What you are installing

One binary, `nexa`. It does not replace your package manager, does not shadow it, and does not need
to be installed by it. Everything except the Nix backend works with the managers your distribution
already ships.

## Building it

Nexa needs a Rust toolchain (1.85 or newer; CI pins 1.91.0) and a C toolchain, because the bundled
SQLite is compiled from source.

```sh
git clone <repository>
cd nexa
cargo build --release -p nexa-cli
install -Dm755 target/release/nexa ~/.local/bin/nexa
```

For a Nix machine, `nix/packages/nexa.nix` is a `pkgs.nexa` derivation: call it with
`pkgs.callPackage`. It is not in nixpkgs yet. `nexa` does
not install itself into a system prefix; it is a single executable with no data files, so
`~/.local/bin` is enough.

### A portable binary

For a binary that runs on any glibc version and on musl distributions (Alpine), build for musl:

```sh
rustup target add x86_64-unknown-linux-musl
sudo apt install musl-tools          # Debian/Ubuntu; use your distribution's equivalent
CC_x86_64_unknown_linux_musl=musl-gcc \
AR_x86_64_unknown_linux_musl=ar \
  cargo build --release --target x86_64-unknown-linux-musl
```

The result is statically linked and runs on Debian 12, Alpine, Void and anything newer. This is
exactly what the CI matrix does before entering each distribution's container, and it exists because
a glibc build of Nexa refuses to start on Debian 12 with `GLIBC_2.xx not found`.

There is no universal binary claim: a build targets one triple. `nexa platform` prints the triple it
is running as, so a wrong-architecture copy is diagnosable rather than mysterious.

## First run

Nexa works with no configuration file at all. This is deliberate and tested: a missing default
`config.toml` is not an error; only a file you named explicitly with `--config` must exist.

```sh
nexa platform                    # what machine is this?
nexa backend list                # what can be used here?
nexa backend doctor              # ask each usable backend to check itself
nexa doctor                      # the full diagnosis, including Nix
```

`nexa platform --json` and `nexa backend list --json` are documented, stable JSON contracts: they
are what the CI matrix parses on eight distributions, and what a script should consume.

## Directories

Nexa follows the XDG base directory specification and never writes to a relative path.

| Purpose | Location | Override |
| --- | --- | --- |
| configuration | `$XDG_CONFIG_HOME/nexa/config.toml` | `--config PATH`, `XDG_CONFIG_HOME` |
| state (SQLite history, recovery journal) | `$XDG_STATE_HOME/nexa` | `paths.state_dir`, `NEXA_STATE_DIR` |
| cache (verified metadata copies) | `$XDG_CACHE_HOME/nexa` | `paths.cache_dir`, `XDG_CACHE_HOME` |

The recovery journal lives at `<state dir>/journal`; see below.

## Root, sudo and doas

Nexa never escalates on its own. `nexa platform` reports whether you are root, and whether `sudo` or
`doas` is available (sudo is preferred when both are), and leaves the decision to you.

```sh
nexa install firefox               # user-scoped operations need no root
sudo nexa backend ...              # only if the operation itself needs root
```

A changing operation in an unprivileged process fails with `PermissionDenied` naming the command to
re-run with `sudo`, rather than prompting or silently doing nothing.

## Per-distribution notes

### Debian, Ubuntu

`apt` is the best-supported native backend: it is the one the `apt` CI job drives against the real
manager's output. `nexa backend info apt` reports `supported`.

### Fedora, RHEL family

`dnf` (and `dnf5`, found through its alias) is implemented and exercised inside a real Fedora
container for detection, discovery and the capability table. No install is performed, so the status
is `partial`.

### Arch

The `pacman` spec covers the official repositories. **There is no AUR support** and none is
planned: an AUR helper builds from a PKGBUILD, which is a different trust model, and treating `yay`
as `pacman` would misreport what ran.

### openSUSE

`zypper` is implemented, including its `|`-separated listing dialect and its history-based
`rollback` capability. Exercised inside a Tumbleweed container, read-only.

### Alpine

`apk` on musl. Two things to know: the musl build above is what runs there, and `apk`'s listing
dialect is space-separated, which the parser handles as its own case rather than by guessing.

### Void

`xbps`. Its `--version` is answered by `xbps-query` rather than by the programs that change state, so
`nexa platform` reports the version found on whichever tool answered — reporting "no version" for a
working manager would be a false blank.

### Gentoo

`portage`, driven through `emerge` with Gentoo's own query tools. Portage builds from source on the
user's machine; Nexa passes the request through and does not pretend to understand ebuilds.

### NixOS

Unchanged from 0.1, and still the only place `nexa system` does anything: `nix/modules/nexa.nix`
provides `services.nexa`. NixOS users are not required to use any native backend, and native-backend
users are not required to have Nix — the two are separate paths.

### Nix on a non-NixOS system

Works, and is treated as an ordinary package manager: `nexa platform` reports Nix as installed, and
says explicitly that this is not NixOS and that Nix is not required. Multi-user and single-user
installations are both supported; a single-user install cannot do system-scope operations and says
so through its capability list.

## Optional integrations

- **Flatpak** — works if `flatpak` is installed. Nexa installs only from remotes you configured; it
  will not add Flathub or anything else, and says so when there is no remote.
- **Snap** — works if `snap` is installed *and* snapd is running. On a machine without snapd, `nexa
  backend doctor` reports that, which is the normal state on many distributions and not an error.
- **AppImage** — needs nothing but a home directory. Nexa stores AppImages in the user's own
  directory, verifies the digest, and writes a desktop entry.

## Interrupted changes

Before Nexa asks a package manager to change anything, it writes a note to
`<state dir>/journal/<id>.json`, and removes it when the manager exits — whatever the exit status. If
you kill Nexa, or the machine loses power, the note survives:

```sh
nexa doctor                        # warns: "… was interrupted while running apt-get …"
nexa verify                        # ask the manager what actually happened
nexa backend forget <id>           # discard the note once you have checked
```

The note records what was **started**, never what was achieved. Whether the packages landed is a
question for the manager, and `nexa verify` is what asks it.

## Uninstalling

Remove the binary and, if you want the history gone, the state directory. Nothing else was touched:
Nexa does not add repositories, does not modify your package manager's configuration, and does not
install a service.
