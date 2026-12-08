# Security Policy

Nexa moves executable code into user environments, so security defects are treated as
release-blocking.

## Reporting a vulnerability

Do **not** open a public issue for security defects. Report privately to the maintainers
(see `docs/security/reporting.md`) with:

- affected crate and version/commit,
- a description of the impact,
- a minimal reproduction (a `package.toml`, index file or command line),
- whether the issue is already public.

You will receive an acknowledgement within 72 hours. Please allow a coordinated
disclosure window before publishing.

## Threat model in one paragraph

Nexa assumes the network is hostile, repositories can be compromised, and archives can be
crafted. HTTPS is *not* trusted as an authenticity mechanism. Repository metadata is
authenticated with TUF (root/targets/snapshot/timestamp, ed25519) and package artefacts
are content-addressed with SHA-256 digests pinned inside signed metadata. Path exhaustion,
symlink escapes and hardlink tricks are rejected before anything is copied into a profile.
Root-privileged operations are explicit, planned and confirmed.

## Scope

In scope: the `nexa` CLI, all `crates/*`, the NixOS module in `nix/modules`, repository
metadata formats, and the developer tools.
Out of scope: vulnerabilities in Nix itself (report upstream), and the user's own NixOS
configuration.

See `docs/security/` for the full model.
