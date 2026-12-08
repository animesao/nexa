# nexa-backend-apps

The optional integrations: **Flatpak, Snap, AppImage**. None of them is required, and a machine
without them is the normal case.

- `run.rs` — `Tool`, the shared runner: search-path resolution, version probe, argv-only spawn,
  recorded argv for tests.
- `flatpak.rs` — install from remotes the user already configured. With no remote the answer is
  `Unsupported` saying Nexa **will not add Flathub**; there is no code path that runs `remote-add`.
- `snap.rs` — `snap` without a running snapd is reported as *unavailable*, not broken.
- `appimage.rs` — Nexa's own store in the user's home: digest verification, storage, desktop entry.

## The rule

**Nexa never configures a third party on the user's behalf.** Enabling a remote changes who the user
trusts, which is not a package manager's decision to make. `tests/fake_apps.rs` asserts it twice: no
`remote-add` argv is ever constructed, and the no-remote error names Flathub.

## What this crate does not do

It does not install Flatpak or Snap, does not start a daemon, does not override an application's own
update channel, and does not verify files on behalf of a manager that cannot verify them — `snap`
simply does not claim `package_verification`.

## Status

Flatpak and AppImage are `partial`; Snap is `experimental`. All three are tested against `/bin/sh`
fakes rather than live installations, and the support table says so.
