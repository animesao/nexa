# Testing

The suite is designed around one constraint: **tests must not need root, the network, or a Nix
installation.** Everything that would normally need one has a real, testable substitute.

## What runs where

| Layer | Tests | Needs |
| --- | --- | --- |
| Crates | unit tests beside the code | nothing |
| `nexa-signing` | `tests/chain.rs` (16) — real chains, real keys, client verification | nothing |
| `nexa-publish-core` | `tests/lifecycle.rs` (10) — publish, promote, tamper | nothing |
| `nexa-sync` | `tests/sync.rs` (3) + 13 unit tests — publish → `file://` → sync → read back | nothing |
| `nexa-system` | 22 unit tests — declaration, generations, plan | nothing |
| `nexa-cli` | `tests/cli.rs` (20), `tests/sync.rs` (5), `tests/system.rs` (11) | a scripted `nix`; a fake profile directory |
| `nexa-backend-nix` | argv and output parsing against the scripted `nix` | a shell |

## The scripted `nix`

`apps/nexa-cli/tests/support/mod.rs` writes a POSIX shell script that keeps profile state in files
and answers the documented subcommands. An `install` really changes what a later `list` reports,
so the CLI is tested end to end without touching `/nix/store`. Where would a test otherwise need
`/nix/store`? The fake reports store paths from a fixed set (`FIREFOX_128`, `HELLO`) that the tests
assert on, and nothing is created on disk at those paths.

## Real repositories, no network

`nexa_publish_core` builds a genuine signed repository in a temporary directory; `nexa_sync` reads
it through the `file://` transport, which is the same code path as HTTPS after the fetch:

```
publish (real signatures) ─► file:// ─► sync (real verification) ─► LocalRegistry (client path)
```

Tests that matter are phrased as client claims, not file claims: *a client can use what was
published*, *a tampered manifest is refused*, *the previous copy survives a failed sync*.

## Security tests worth naming

| Test | Asserts |
| --- | --- |
| `a_published_package_is_readable_by_a_client` | the published tree verifies and resolves |
| `replacing_a_published_version_is_refused` | same version, different bytes is an error |
| `a_tampered_manifest_is_detected_before_signing` | the publisher refuses to sign a lie |
| `a_repository_without_a_pin_is_refused_before_anything_is_written` | no first-use without consent |
| `a_wrong_pin_refuses_even_with_first_use_consent` | a pin is authoritative |
| `a_tampered_manifest_is_refused_and_the_previous_copy_survives` | failure is not damage |
| `a_rolled_back_repository_is_refused` | replay of older metadata fails |
| `sync_refuses_without_permission_from_the_declaration` | `allowRebuild = false` is honoured |
| `rebuild_with_apply_refuses_when_nixos_rebuild_is_absent` | no silent no-op reconfiguration |

## Running it

```console
$ cargo fmt --all -- --check
$ cargo clippy --workspace --all-targets -- -D warnings
$ cargo test --workspace
```

CI runs the same three, plus a formatting job that commits `cargo fmt` on non-`main` branches and
then verifies it. `RUSTFLAGS=-D warnings` is set for the whole workflow, so a warning is a failure.

## Limitations, stated

- No test evaluates the NixOS module; nothing in CI runs `nix`, `nixos-rebuild` or `nix eval`.
  The module is reviewed by hand against the NixOS option conventions of 24.05+.
- No test performs a real HTTPS fetch. TLS, redirects and the plaintext refusal are covered by
  `nexa-network`'s policy tests, not by an integration test against a live server.
- `nexa sync` is tested over `file://`; the HTTPS path differs only in the transport.
