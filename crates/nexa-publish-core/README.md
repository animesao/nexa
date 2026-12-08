# nexa-publish-core

The publishing pipeline without argument parsing: validate → write → sign → prove → promote.

## What this crate owns

- Publication validation beyond the format rules: a pinned flake revision, a supported backend,
  a channel that matches the request, systems Nexa actually targets (`validate`).
- Reading and writing a repository tree — descriptor, channel indexes, manifests — with the
  guarantee that nothing invalid is written to disk (`repo`).
- `publication.json`, the record that lets promotion copy tested bytes instead of rebuilding
  them (`record`).
- The pipeline itself: `publish`, `promote`, `resign` (`pipeline`).

## What this crate deliberately does not own

- Signing primitives and keys: `nexa-signing`.
- Verification: `nexa-security`. The pipeline calls the verifier on its own output, so it cannot
  succeed with metadata a client would reject.
- Running `nix build`: the binaries do that and hand the outputs in. Keeping the build out of
  here means the pipeline can be tested without a Nix installation.

## The two rules that matter most

1. **A published version is never replaced with different content.** Republishing identical
   bytes succeeds and changes nothing; republishing different bytes under the same version is an
   error. Otherwise a compromised targets key could serve new code under a version users trust.
2. **Promotion does not rebuild.** `promote` copies the target entry and the artefact digests
   from the source channel, so `stable` contains bit-for-bit what `testing` contained.
