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

Two limits, both real and neither closed by Stage B:

* Only `nexa-source-nix` has a test asserting its claimed set. The other three adapters are not
  covered by that check, so "claims what it implements" is proven for one adapter and **unverified**
  for the rest.
* `validate_compatibility` is claimed by all four adapters and backed by no method, and `verify` is
  claimed by none. `docs/sources/status.md` records the first as a false claim; the disposition of
  both is a pending decision, not a documented design.

`Unsupported` is not a failure. It is not transient, it does not stop a search across other sources,
and it is the correct answer for a source declining an operation it never claimed.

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
  "is the tool here / is this even the right distribution" — not "does the network work".
* **No shell strings, ever.** A command is an `Invocation`: a program and an argument vector. Tests
  assert that metacharacters stay in one element.
* **Downloads are verified.** `download` returns `Downloaded`, which carries the SHA-256 of what
  actually arrived beside the digest that was published, and `verify_bytes` refuses a mismatch.
  `verified()` is **false** when nothing was published — "no digest to check" is not "verified".

## Testing without the tool

`Runner` is the seam through which an adapter runs a program. Production uses `LiveRunner`, which
delegates to the existing `nexa_backend::ProcessRunner` (no shell, output caps, timeouts). A test
passes a scripted `Runner` and asserts the command the adapter *chose*, what it did with the output,
and what it refuses. That is why `nexa-source-nix` has tests even though CI has no `nix` binary.

What those tests do **not** prove is that a given Nix release prints what the parser expects. The
parser accepts all three `nix search --json` shapes seen in the wild and refuses anything else with
an excerpt, but the version-by-version claim is unverified — see `docs/sources/status.md`.
