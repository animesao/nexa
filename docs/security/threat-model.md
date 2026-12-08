# Nexa threat model

Nexa installs executable code into a user's environment and, on request, into a system
profile. A compromise of that path is a compromise of the machine, so the security model is
stated explicitly and every mitigation names the code that implements it.

## Assets

| Asset | Why it matters | Where it lives |
| --- | --- | --- |
| Installed software | Runs with the user's privileges | Store paths referenced by the profile |
| The profile | Defines *which* software runs | `<state_dir>/profiles/<name>`, Nix profile symlinks |
| Repository trust roots | Decide what may be installed at all | Built-in trust store, `trusted_metadata` table |
| The local state database | History, drift detection, diagnostics | `state.sqlite3` |
| The user's home and system config | Never Nexa's to modify | Untouched by design |

## Adversaries and assumptions

Assumed hostile or untrustworthy:

- **The network.** HTTPS gives confidentiality and server authentication, not *author*
  authentication. A compromised CDN, mirror or TLS front end must not be able to alter
  packages.
- **A repository that is compromised or malicious.** Including a repository the user added
  themselves.
- **Crafted archives.** tar files with `..` components, absolute paths, symlink chains that
  escape the extraction root, hardlinks to earlier entries, duplicate paths, devices, fifos,
  setuid bits, or declared sizes that lie.
- **A local attacker with the same privileges as the user.** Out of scope for protection;
  Nexa does not escalate privileges to defend against it, and states this rather than
  pretending otherwise.
- **A machine-level attacker with root.** Out of scope; root can rewrite everything Nexa
  checks.

Trusted:

- The ed25519 implementation in `ed25519-dalek` (no hand-rolled cryptography anywhere in Nexa).
- SHA-256 as the content digest.
- The Nix daemon and store, to the extent documented (Nexa does not defend against Nix itself).
- The Rust standard library and the dependencies pinned in `Cargo.toml`.

## Threats and mitigations

### T1 - Tampered repository metadata

*Threat.* An attacker who controls a mirror rewrites an index to point at their own package.
*Mitigation.* Channels are TUF-signed: `root`, `timestamp`, `snapshot` and `targets` roles,
ed25519 signatures over canonical JSON. Verification order, expiry and version-rollback
checks live in `nexa_security::tuf` (`verify_root`, `verify_timestamp`, `verify_snapshot`,
`verify_targets`, `verify_update`) and are driven by `nexa_repository::source`.

### T2 - Key compromise / rollback

*Threat.* An old, validly signed index is replayed, or a leaked lower role key is used.
*Mitigation.* Thresholds are per role (`RoleDef`), the root role must be signed by the
built-in trust root (`require_official_root`), versions must increase monotonically
(`TrustedVersions`), and metadata must not exceed its signed expiry nor
`max_metadata_age_secs`. A channel not allowed by `TrustPolicy` cannot be installed.

### T3 - Tampered package artefact

*Threat.* Metadata is genuine but the archive body is swapped.
*Mitigation.* Every artefact digest is pinned inside signed `targets` metadata and checked
with `verify_artefact`/`verify_manifest` before use. Manifests are additionally re-checked
against the digest in the index every time they are read (`LocalRegistry::manifest`), so an
edited `package.toml` on disk cannot masquerade as reviewed.

### T4 - Archive escape (zip-slip, symlink escape, hardlink tricks)

*Threat.* Extraction writes outside the target directory, or plants a symlink that later
writes do.
*Mitigation.* `nexa_security::archive::inspect` normalises every path, rejects `..` and
absolute paths outside an allowed prefix, rejects device/fifo/socket entries, rejects
setuid/setgid, rejects duplicate paths, requires hardlink targets to be earlier entries,
limits symlink hops, and enforces entry-count/size limits. `join_within` re-proves
containment immediately before any write, as defence in depth.

### T5 - Resource exhaustion

*Threat.* A package or index makes Nexa allocate unbounded memory, fill the disk, or hang.
*Mitigation.* `ArchiveLimits` (200k entries, 16 GiB total, 8 GiB per entry), index size and
entry-count validation, cached-download size limits, resolver depth limit (64) and the
process runner's mandatory timeout with process-group kill.

### T6 - Command injection into the backend

*Threat.* A package id, URL or version that turns into shell syntax when passed to Nix.
*Mitigation.* No shell is ever involved: the process runner takes `Vec<String>` arguments
(`nexa_backend::process::ProcessRunner`), installables are constructed by
`nexa_backend_nix::installable::Installable` which rejects anything that is not a valid flake
reference or store path, and `StorePath::parse` validates every path handed to a backend.

### T7 - Privilege escalation through scope confusion

*Threat.* A user-scope command silently mutates the system profile, or a system operation
runs without an explicit decision.
*Mitigation.* `ProfileRef` carries an explicit `Scope`; the Nix adapter refuses system-scope
profile paths outside `/nix/var/nix/profiles/system` and `/etc/nexa`
(`NixBackend::check_scope`). Nexa never elevates privileges itself: it reports what would need
root and stops.

### T8 - Supply-chain compromise of Nexa's own build

*Threat.* A dependency or the toolchain introduces malicious behaviour.
*Mitigation.* Dependencies are pinned and reviewed, `unsafe_code` is forbidden workspace-wide,
the toolchain is pinned in `rust-toolchain.toml`, and adding a dependency requires an entry in
`DECISIONS.md`. Release artefacts are built in CI from a tagged commit.

### T9 - Unfree or policy-violating packages

*Threat.* A user installs software they are not licensed to use, or an organisation's policy
is bypassed.
*Mitigation.* `build.unfree` is part of the manifest and `TrustPolicy` defaults to
`allow_unfree = false`; the resolver refuses restricted licences unless the policy allows
them, and the refusal is a user-facing error, not a silent skip.

## Residual risks

- **A compromised root key.** TUF thresholds and offline root keys reduce but do not remove
  this; recovery requires shipping a new trust root.
- **Malicious *legitimate* packages.** A package that builds and installs correctly can still
  be malware. Nexa verifies provenance and reproducibility, not intent.
- **Nix store trust.** If the local store or daemon is compromised, Nexa inherits it.
- **Metadata freshness versus availability.** A strict expiry means an offline mirror cannot
  be used past its expiry; Nexa fails closed.

## Reporting

See `SECURITY.md`. Privately, with the affected crate, the impact, and a minimal reproduction.

### T8 - A substituted first root (trust-on-first-use abuse)

*Threat.* An attacker who controls the network at the moment of a repository's first sync offers
their own root, and every later document verifies against it.
*Mitigation.* A first root is accepted only when its fingerprint is pinned
(`nexa repo add --root-key`) or the user asked for `--trust-on-first-use`
(`nexa_repository::trust::accept_first_root`). A pin that does not match refuses even with
first-use consent. The refusal prints the fingerprint the server presented, so a user who cannot
pin out of band still has to make the decision explicitly.

### T9 - Cache poisoning after a failed sync

*Threat.* A sync that fails half-way leaves a partially written local copy, and a later read uses
it.
*Mitigation.* `nexa_sync::Store` writes to `staging/` and swaps it in with two renames; the copy is
only live once it carries a `sync.json` record. A failure discards the staging directory and the
previous copy stays live (`Store::commit`, `Store::recover`, tests
`recovery_restores_a_copy_whose_swap_was_interrupted`,
`a_tampered_manifest_is_refused_and_the_previous_copy_survives`).

### T10 - Silent reuse of expired metadata (freeze)

*Threat.* A repository stops publishing; a client keeps using yesterday's metadata and installs a
version the repository has already withdrawn.
*Mitigation.* The verified copy records the earliest expiry among its documents. Reading it for new
work fails once that passes (`SyncError::OfflineExpired`); `nexa sync --offline` reports the age
and `expired: true` without pretending the data is current. Versions are also compared against
what the client already accepted, so a replayed old document is refused even before it expires.

### T11 - A NixOS reconfiguration Nexa did not describe

*Threat.* A package manager that generates system configuration can change services, users or the
bootloader without the user reviewing it.
*Mitigation.* Nexa never generates the configuration it applies. `nexa system plan` is computed
from data and changes nothing; `nexa system rebuild` requires `services.nexa.allowRebuild = true`
plus `--apply`/`--switch`; `nexa system rollback` requires `--apply`; both refuse outright when
`nixos-rebuild` is absent. Bootloader and partition operations do not exist in the codebase.
