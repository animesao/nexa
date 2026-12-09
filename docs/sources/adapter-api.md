# The source adapter API

A **source** is a place software comes from. Nexa already had two contracts — a *build backend*
(`PackageBackend`, which realises a package with Nix) and a *system backend* (`SystemBackend`,
which drives a distribution's manager). Neither can answer "search a remote catalogue and tell me
what fits this machine", which is what Nixpkgs, the AUR, a Nexa catalogue and GitHub each need to
answer in their own terms. `nexa-source` is that third contract.

```text
              ┌──────────────┐
   query ────▶│   Adapter    │────▶ candidates (identity, trust, artifact, warnings)
              └──────────────┘
                     ▲
      ┌──────────────┼────────────────┬──────────────┐
  Nixpkgs        AUR / GitHub       Nexa catalogue   apt, dnf, pacman, ...
```

## Crates

| Crate | Contains | Depends on |
|---|---|---|
| `nexa-source` | identity, capabilities, models, the `Adapter` trait, the `Registry`, the `Runner` seam, digest verification | `nexa-backend` (for `ProcessRunner`) |
| `nexa-source-nix` | Nixpkgs, through the `nix` CLI | `nexa-source` |
| `nexa-source-aur` | the AUR RPC, PKGBUILD review, `BuildPlan` | `nexa-source`, `nexa-network` |
| `nexa-source-github` | GitHub Releases and asset selection | `nexa-source`, `nexa-network`, `nexa-platform` |
| `nexa-source-catalogue` | any Nexa repository, one instance per repository | `nexa-source`, `nexa-repository` |

Nothing here duplicates a package manager. The adapters produce *candidates*; installation stays
where it already was (`nexa-backend-nix` for Nix, `nexa-backend-native` for apt/dnf/pacman/…,
`nexa-backend-apps` for Flatpak/Snap). The AUR adapter builds a `.pkg.tar.zst` and hands it to the
existing pacman backend, which is why pacman was not rewritten.

## Identity

```rust
"nixpkgs:firefox"        // SourceKind::Nixpkgs, name "firefox"
"pacman:firefox"         // SourceKind::Native, manager "pacman"
"aur:yay"                // SourceKind::Aur
"github:owner/repository"
"nexa:com.example.supereditor"
```

`PackageIdentifier` is the only accepted spelling, and it enforces three rules:

1. **A native name must name its manager.** `native:hello` does not parse. `hello` means a different
   package to apt, dnf and pacman, and an earlier milestone compared the wrong package because a
   bare string had no provenance.
2. **An unknown prefix is refused, not guessed.** `pacmn:firefox` is a typo; it is not a request to
   search every catalogue.
3. **A non-native identifier cannot name a manager.** `aur:yay` already says who builds it; a second
   qualifier would give one package two spellings, and two spellings is how deduplication fails.

Which *catalogue* serves `nexa:foo` is a configuration question, not part of the identity, so the
registry's priority decides and there is one canonical spelling.

## Capabilities

`SourceCapability` is a **separate vocabulary from `nexa_backend::Capability`**. That enum answers
"what can this manager do to this machine"; this one answers "what can this source tell me, or fetch
for me". A source that only searches should not look like a backend.

```
detect  search  info  resolve  list_installed  install  remove  upgrade
refresh  download  verify  validate_compatibility  check_updates
```

The rule is enforced by construction: `Adapter::search` (and its siblings) have **default
implementations that return `SourceError::Unsupported`**. A source overrides only what it really
implements. `nexa source list` prints the resulting set, so a capability cannot be advertised by
existing in an enum.

Two capabilities in that list have **no method behind them**, and no adapter claims either:

* `validate_compatibility` was claimed by all four adapters until Stage B removed the claim. Nothing
  implemented it, and nothing could: deciding whether a candidate fits a machine is the resolver's
  job, computed centrally from the candidate's own metadata, so no source is ever asked. The variant
  is deliberately **kept in the enum** so an older `--json` document or a stored capability set
  still deserialises; it is now inert and must not be claimed by any adapter.
* `verify` is claimed by nobody, correctly. See [Digests and verification](#digests-and-verification)
  for what it would have to mean.

Every adapter has a test asserting that it does **not** claim either of them. That is the contract
the trait can keep: a claimed capability has a method, and a capability without a method is not
claimed. Each of the four adapters' test modules has
`it_does_not_claim_a_capability_it_has_no_method_for` (the Nix one is
`no_adapter_claims_a_capability_the_trait_has_no_method_for` in `tests/nixpkgs.rs`), and
`the_adapter_claims_only_what_it_implements` in the same file is the positive half: the capabilities
it does claim are the ones it really implements.

**Migration note.** Removing the claim changed public output: `nexa source info` and
`nexa source list --json` no longer print `validate_compatibility` for any source, and the
"capabilities" line in `nexa source info` moved it from supported to `not supported`. Any consumer
matching on the string will see it disappear from the supported list and appear in the unsupported
list; nothing else changed shape. The enum value itself still parses, so a document produced by an
older build loads without error.

`Unsupported` is not a failure. It is not transient, it does not stop a search across other sources,
and it is the correct answer for a source declining an operation it never claimed.

## Digests and verification

Five different things get called "verified". They are not interchangeable, and the code supports
exactly two of them:

| Thing | Exists? | Where | What it proves |
|---|---|---|---|
| a checksum in the metadata | yes | `PackageMetadata.checksum` | what the **source said**; Nexa has not checked it |
| an expected digest given to `download` | yes | `Downloaded::expected` | what the **caller asked for** |
| a comparison of arrived bytes against that digest | yes | `Downloaded::verified()`, `verify_bytes` | that they match, **or** that nothing could be checked |
| a signature check | **no** | — | nothing |
| a post-install check on the machine | **no** | — | nothing |

`verified()` is `false` when no digest was published — "no digest to check" is not "verified" — and
`no_published_digest_is_not_verified` asserts it.

`SourceCapability::Verify` means the third row only, and it means the whole of it: obtain an
expected digest from a trusted source, obtain the bytes, compute the digest independently, compare,
and **refuse to pass the artifact on when they differ**. Digest checking inside `download` is *not*
this capability, because the expected digest there comes from the caller rather than from a trust
decision about the source. No adapter claims `Verify`, and this document is not a claim that any
does.

## `available()` means configured

`Adapter::available()` is synchronous, cheap, and called in a loop, so it cannot do I/O. All four
adapters answer from configuration alone and return `Ok(())`; a failure becomes a named
`SourceError::Unavailable` when a command first tries to use the source.

Four questions are separate and only two can be answered cheaply:

| Question | Who answers | Cost |
|---|---|---|
| configured? | `Adapter::available()` | none |
| permitted? | `enabled` plus `TrustLevel::requires_consent` | none |
| searchable? | the claimed capabilities | none |
| reachable right now? | nothing, until a command tries and reports the failure | one request |

`nexa source list` and `nexa source info` therefore report **`configured`**, not `available`. An
earlier version printed `available`, which read as "this works" when the only fact known was "this
is set up". `resolve` still asks every enabled source: reachability is discovered by asking, not by
pre-checking. **Do not** turn `available()` into a network probe, and do not treat `configured` as
permission to use a source — consent is the trust rule's job.

## Trust

`TrustLevel` is ordered and **changes behaviour**:

| Level | Install requires |
|---|---|
| `untrusted` | `--allow-untrusted` |
| `unsigned` | `--allow-untrusted` |
| `user-trusted` | nothing |
| `community-trusted` | nothing |
| `official` | nothing |

The decision is a method (`requires_consent`), not a label, so the install path cannot forget it.
Two derivations matter:

* **AUR candidates are always `untrusted`.** There is no signature to check, and no configuration
  raises the level.
* **A catalogue that declares itself `official` but lists no signing key is `unsigned`.** The
  declaration is the publisher's claim; the empty key list is the absence of the thing that would
  make it checkable. One field edit cannot make a community repository official.

## Writing an adapter

```rust
#[async_trait]
impl Adapter for MySource {
    fn descriptor(&self) -> &SourceDescriptor { &self.descriptor }   // id, kind, trust, capabilities
    fn available(&self) -> Result<(), SourceError> { /* cheap, no I/O */ }

    async fn search(&self, query: SearchQuery<'_>) -> Result<SearchPage, SourceError> { /* … */ }
    async fn info(&self, id: &PackageIdentifier) -> Result<Candidate, SourceError> { /* … */ }
    async fn versions(&self, id: &PackageIdentifier) -> Result<Vec<Candidate>, SourceError> { /* … */ }
    async fn download(&self, candidate: &Candidate) -> Result<Downloaded, SourceError> { /* … */ }
}
```

Then `registry.register(Box::new(source), priority)`. Priorities in use: official catalogue 10,
Nixpkgs 40, AUR 60, GitHub 70, community catalogue 80, user catalogue 90, unsigned 95.

Rules that hold for every adapter:

* **`available()` is synchronous and cheap.** It is called in a loop over every source. It answers
  "is this configured" — not "is the tool here" and not "does the network work". Its result is
  reported as `configured`.
* **No shell strings, ever.** A command is an `Invocation`: a program and an argument vector. Tests
  assert that metacharacters stay in one element.
* **Downloads are verified against what the caller expected.** `download` returns `Downloaded`,
  which carries the SHA-256 of what actually arrived beside the expected digest, and `verify_bytes`
  refuses a mismatch. `verified()` is **false** when nothing was expected — "no digest to check" is
  not "verified". This is not `SourceCapability::Verify`; see above.

## Testing without the tool

`Runner` is the seam through which an adapter runs a program. Production uses `LiveRunner`, which
delegates to the existing `nexa_backend::ProcessRunner` (no shell, output caps, timeouts). A test
passes a scripted `Runner` and asserts the command the adapter *chose*, what it did with the output,
and what it refuses. That is why `nexa-source-nix` has tests even though CI has no `nix` binary.

What those tests do **not** prove is that a given Nix release prints what the parser expects. The
parser accepts all three `nix search --json` shapes seen in the wild and refuses anything else with
an excerpt, but the version-by-version claim is unverified — see `docs/sources/status.md`.
