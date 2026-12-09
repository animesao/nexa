# Multi-source milestone: what is done, and how it is known

Every line below is evidence-backed or says plainly that it is not. "A file exists" is not evidence
and is not used as any status here.

Legend: **DONE** — implemented and exercised by a test that would fail if the behaviour broke.
**PARTIAL** — implemented, but a stated part is unexercised. **NOT IMPLEMENTED** — absent, and not
advertised by any capability.

Verification used throughout: CI run on branch `arena/dbef1378-nexa`, `check-test-clippy` (build,
`cargo test --workspace`, `clippy -D warnings`, `rustfmt --check`), plus the `aarch64 (build and
test)` job. The sandbox has **no Rust toolchain**, so CI is the compiler; every fix in this
milestone was found by a failing CI job and re-verified by a green one.

## Foundation

| Item | Status | Evidence |
|---|---|---|
| `nexa-source` crate: identity, capabilities, models, `Adapter`, `Registry`, `Runner`, digest verification | DONE | 40+ unit tests in the crate |
| Canonical `PackageIdentifier` (`nixpkgs:`, `pacman:`, `aur:`, `github:`, `nexa:`) | DONE | `identity::tests::*` — including that `native:hello` and `pacmn:firefox` are refused |
| `SourceCapability`, separate from `nexa_backend::Capability` | DONE | `capability::tests::*`; `nexa-backend` untouched |
| `TrustLevel` that changes install behaviour | DONE | `model::tests::trust_is_ordered_and_only_the_low_two_need_consent`; asserted again end-to-end in `apps/nexa-cli/tests/sources.rs` |
| `Registry`: priority, replacement, usability, identifier routing | DONE | `registry::tests::*` |
| Download verification (`sha256`, refuses mismatch) | DONE | `download::tests::*` pinned to the SHA-256 test vectors |
| `Fetcher::get_with_headers` (token never in a URL) | DONE | added with a default that *refuses*, so a fetcher cannot silently drop the credential |

## Unified candidate and resolver (RFC-012 Stage A)

| Item | Status | Evidence |
|---|---|---|
| `UnifiedCandidate`: typed package type, provenance, compatibility, 12 optional metadata fields | DONE | `candidate::tests::*` and `tests/unified_candidate.rs` — provenance is copied verbatim, and a source may not claim a type it cannot produce |
| Four-state compatibility with field-level checks | DONE | `compatibility::tests::*` — including that an unstated requirement is neutral while "we confirmed nothing" is `Unknown` |
| Validation split into identity / shape / trust | DONE | `tests/unified_candidate.rs` — each stage asserted separately, and unknown metadata does **not** invalidate |
| Deterministic ranking over eight documented keys | **ACCEPTED** | `tests/resolver.rs` — the input is rotated and reversed and the order does not change; the tie-break is the fingerprint-prefixed identity, so two catalogues serving one `id@version` cannot tie |
| Typed rejections, nothing dropped silently | DONE | 13 variants, `every_rejection_has_a_stable_code` |
| Duplicate and confusion handling | DONE | `(fingerprint, identity)` keying; a repository path and a package name are not merged |
| `nexa resolve` with `--json` | DONE | `apps/nexa-cli/tests/resolve.rs`, ten tests, offline |
| `SourceCapability::ValidateCompatibility` | **REMOVED FROM ALL ADAPTERS** | the claim was false — no trait method, nothing implemented it. Removed from the four descriptors; the enum variant is kept inert so old documents still deserialise. Each adapter has a test asserting it does not claim it. See RFC-012 §21.2 |
| `SourceCapability::Verify` | **DEFINED, UNCLAIMED, UNIMPLEMENTED** | means checking fetched bytes against an expected digest from a trusted source. No adapter claims it and none implements it; `download`'s digest check takes its expectation from the caller, which is a weaker thing. RFC-012 §21.3 |
| `resolve --source github` says nothing | **SILENT SKIP** | github honestly claims no `search`, and `resolve` skips a source without the capability **without a `failed_sources` row**, so "nothing was asked" and "nothing matched" look identical. The capability contract is right; the CLI's silence is not. Stage C, not fixed here — RFC-012 §21.7 |
| reporting `configured`, not `available` | **FIXED** | `available()` answers from configuration alone, so the CLI now reports `configured` and states that it does not mean the source was reached. The method keeps its name; the output does not overstate it. `resolve` still searches every enabled source. RFC-012 §21.4 |
| Install / remove / upgrade through sources | NOT IMPLEMENTED | Stage A stops at ranking. No plan, no consent token, no journal |
| Live validation of any source | NOT IMPLEMENTED | no real source was contacted in this milestone |

## Sources

| Source | Status | What is exercised | What is not |
|---|---|---|---|
| Nixpkgs | PARTIAL | search/info/versions against a scripted runner; three `nix search --json` shapes parsed; empty query refused before `nix` runs; missing `nix` → `Unavailable`; timeout → transient; unparseable output → `Invalid` | not run against a real `nix` binary of any version |
| AUR | PARTIAL | RPC search/info against a scripted fetcher; v5/v6 shapes; `type=error`; PKGBUILD review; `BuildPlan` refuses root and refuses without consent | `makepkg` never executed; no clean-chroot build; nothing installed |
| GitHub Releases | PARTIAL | asset selection (arch, libc, glibc version, manager, portable-first), `NexaToken` redaction, `owner/repo` validation, rate-limit classification, release JSON parsing | no live API call; no token exercised against GitHub |
| Nexa catalogue | PARTIAL | trust derivation from `repository.json`, search/info/versions over a parsed index, digest-checked `download` against a stub fetcher | not run against a live or signed repository in this milestone |
| APT/DNF/Zypper/APK/pacman via `nexa-backend-native` | unchanged | previous milestone's tests still pass | see `REPORT-LIVE.md` |
| Flatpak / Snap / AppImage | unchanged | previous milestone | fake-tested only, as before |

## Interfaces

| Item | Status | Evidence |
|---|---|---|
| `nexa source list` | DONE | `apps/nexa-cli/tests/sources.rs` |
| `nexa source info <id>` — prints capabilities **and** the absent ones | DONE | same file |
| `nexa source search <query>` — per-source outcomes, failures named | DONE | same file |
| Unified `nexa search` / `info` / `install` across sources | NOT IMPLEMENTED | `nexa search` still reads only the configured registry. No cross-source install path exists, and no capability is advertised for one. |
| `nexa check-updates` | NOT IMPLEMENTED | absent; nothing claims it |
| `nexa repository index` (generator) | NOT IMPLEMENTED | absent |
| `nexa package validate` | NOT IMPLEMENTED | absent (schema validation exists inside the manifest crate and `publish`) |
| `nexa repo add` with a trust prompt | NOT IMPLEMENTED | `nexa repo` is unchanged from the previous milestone |

## The specification items, one by one

| Requirement | Status | Note |
|---|---|---|
| capability-based contracts returning `unsupported` | DONE | default trait methods return it; tests assert it |
| shared models (Package, PackageVersion, …) | PARTIAL | `Candidate` (≈Package+Version), `Artifact`, `SourceDescriptor`, `TrustLevel`, `Downloaded` exist. `InstallationRecord`, `UpdateCandidate`, `PackageCompatibility`, `RepositoryMetadata` do not have source-layer types; the ledger and repository crates already model the first, third and fourth. |
| Registry with auto-detect, enable/disable, priority, trust, diagnostics | PARTIAL | priority, trust, availability and diagnostics exist. Enabling/disabling is a field on the descriptor with no config surface yet. |
| Nixpkgs: modern CLI, per-version verification, never edits `/etc/nixos` | PARTIAL | the adapter reads only; it has no code path that writes a configuration or a profile |
| Pacman: complete the existing backend, no second adapter | DONE (unchanged) | `nexa-backend-native` already drives pacman; the AUR adapter hands it a built package |
| AUR: RPC, review, unprivileged build, no root | PARTIAL | review and the root refusal are done and tested; the build itself is not implemented |
| AUR: clean chroot | NOT IMPLEMENTED | absent; would need `devtools`/`systemd-nspawn` and cannot run unprivileged in CI |
| Nexa repository: own format, no server, no SQL | DONE (unchanged) | `documented` in `docs/package-format/repository.md`; JSON only, files only |
| GitHub: REST, optional token, rate limits, caching, 403/404/429 | PARTIAL | token, 403/404/429 and asset matching done; ETag caching is available through the fetcher and not yet wired into the GitHub adapter |
| GitHub: never auto-published to a catalogue | DONE | the GitHub crate contains no publishing code at all |
| local Nexa registry for portable apps, XDG layout | unchanged | `nexa-backend-apps` AppImage store |
| safe extraction (tar/zip) | NOT IMPLEMENTED | no extraction code was added; `target.xz`/portable install is not implemented |
| ownership and rollback for portable apps | NOT IMPLEMENTED | — |
| unified `search`/`info`/`install`/`remove`/`refresh`/`check-updates`/`upgrade` | PARTIAL | `source list/info/search` exist, and `resolve` was added; `refresh` is `update` (D-044) and unchanged; install/remove/upgrade/check-updates are not routed through sources |
| TUF trust levels that change install behaviour | PARTIAL | the *level* is implemented and changes behaviour; the TUF verification it would rest on exists in `nexa-security` and is not yet consulted by the catalogue adapter |
| index generator (deterministic, sharded, ETag) | NOT IMPLEMENTED | `nexa-repository` writes indexes for publishing; no catalogue-scale generator |
| community repositories over Git/HTTPS/local | PARTIAL | HTTPS and a local directory are representable; the Git transport is not implemented |
| upstream update automation producing PRs | NOT IMPLEMENTED | absent |
| developer docs, catalogue template, hardened Actions | PARTIAL | this document, `docs/sources/adapter-api.md`, `docs/sources/audit.md`; no catalogue template; `release.yml` is hardened from the previous milestone and unchanged |
| full unit/integration/regression/security tests | PARTIAL | unit and integration tests are in place for everything above; no security test suite beyond the trust and digest tests |

## Known gaps in the tests themselves

* The Nix parser is tested against three JSON shapes that were written down, not captured from
  running Nix releases. If a version emits a fourth shape, `search` will report `Invalid` rather than
  an empty list — the correct failure, but still a failure.
* GitHub asset selection is tested against constructed API JSON. The `digest` field's presence on
  real releases is assumed, not measured.
* `nexa source search` in CI runs against a scripted `nix` from the test fixture; the `aur` and
  `github` sources are listed as *failed* there, which is the behaviour the test asserts.
