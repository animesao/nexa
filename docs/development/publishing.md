# Publishing a package

Publication exists as the `nexa-publish-core` library. **There is no `nexa publish` command yet** —
argument parsing for it is Phase 9 work, and a command that prints invented output would be a bug.
This page documents the pipeline as the library exposes it, which is also how the integration
tests drive it.

## 1. Write the manifest

See `docs/package-format/manifest.md`. Two rules bite at publication time, not at validation time:

- `build.flake` must pin a **full 40-character** commit. A branch or short revision is refused
  (`PublishError::Refused`), because it can point at different code tomorrow.
- `repository.channel` must equal the channel you publish to. Publishing a `testing` manifest into
  `stable` is refused rather than silently re-signed.

## 2. Validate

```rust
let validated = nexa_publish_core::pipeline::validate(&manifest)?;
```

Validation goes beyond the format check: supported backend (`nix` only), a pinned revision,
systems Nexa targets. Untested systems are a *warning* on `PublicationOutcome::warnings`, not a
refusal.

## 3. Publish

```rust
use nexa_publish_core::{pipeline::{publish, PublishRequest}, repo::Repository};
use nexa_signing::keys::KeySet;

let keys = KeySet::load_from(&key_dir)?;             // one key per role
let repo = Repository::create(&dir, "nexa-official", "Nexa Official",
                              RepositoryKind::Community, "https://packages.example.org/",
                              &[Channel::Stable, Channel::Testing])?;
let outcome = publish(&keys, &PublishRequest {
    repository: &repo,
    manifest_text: &text,          // exact bytes that will be digested
    channel: Channel::Testing,
    published_by: "release-bot".into(),
    outputs: vec![],               // filled in when a build ran in this invocation
    derivation: Some(drv_path),
}, &ExpiryPolicy::default())?;
assert!(outcome.changed);
```

What happens, in order (`nexa_publish_core::pipeline::publish`):

1. parse and validate;
2. write `packages/<id>/<version>/package.toml` verbatim — its digest is what the index names;
3. upsert the entry in `<channel>/index.json`;
4. write `publication.json` (outputs, derivation, maintainer, timestamp);
5. re-sign the chain — targets, snapshot, timestamp;
6. the caller writes it with `nexa_signing::repo::write_chain`, which stages
   `metadata.staging/` and swaps it in with renames, so a reader never sees a half-written chain.

Republishing identical bytes returns `changed = false`. Republishing **different** bytes under a
published version is `PublishError::AlreadyPublished` — that is how a compromised targets key would
otherwise serve new code under a version users already trust (D-021).

## 4. Promote

```rust
promote(&keys, &repo, "hello", "1.0.0", Channel::Testing, Channel::Stable, &policy)?;
```

Promotion copies the index entry and the artefact digests from the publication record. It does not
rebuild, so `stable` contains bit-for-bit what `testing` contained (D-020).

## 5. Keys

`KeySet::generate_in(&dir)` creates four keys (`root`, `targets`, `snapshot`, `timestamp`), each
written `0600`, refusing to overwrite an existing set. `KeySet::load_from(&dir)` reads them back and
refuses a file that is group- or world-readable, or whose recorded id does not match its material.

Keys live outside the repository tree; the publisher never writes private material into what it
publishes. The root key belongs on separate media — see `docs/security/key-management.md`.

## Local test repository

The integration tests build a repository exactly this way:

```
nexa_publish_core::tests/lifecycle.rs
  publish_to()  →  Repository::create + publish (real signatures)
                →  a client reads it and sees the package
```

`crates/nexa-sync/tests/sync.rs` then serves the same tree over `file://` and syncs it, which is
the full path a user's machine takes minus TLS. No test publishes anywhere a real user can fetch
from.
