# Backend API

The contract a distribution's package manager implements, and the rules that contract exists to
enforce.

## Why a second trait

`nexa-backend` already had `PackageBackend`, which is the *artifact* contract: build a derivation,
realise it, put it in a profile, roll a generation back. That is what the Nix backend does and what
publishing needs. It cannot describe apt: there is no derivation to build and no store path to
verify, and a trait that a backend cannot implement without lying is the wrong trait.

So 0.2 adds `SystemBackend` in `crates/nexa-backend/src/system.rs`:

```rust
#[async_trait]
pub trait SystemBackend: Send + Sync + std::fmt::Debug {
    fn name(&self) -> &'static str;
    fn capabilities(&self) -> Capabilities;
    async fn detect(&self) -> Result<()>;
    async fn health_check(&self) -> Result<HealthReport>;
    async fn search(&self, query: &str) -> Result<Vec<SystemPackage>>;
    async fn info(&self, name: &str) -> Result<SystemPackage>;
    async fn list_installed(&self) -> Result<Vec<SystemPackage>>;
    async fn install(&self, request: &SystemRequest, sink: &dyn ProgressSink) -> Result<SystemOutcome>;
    async fn remove(&self, request: &SystemRequest, sink: &dyn ProgressSink) -> Result<SystemOutcome>;
    async fn upgrade(&self, request: &SystemRequest, sink: &dyn ProgressSink) -> Result<SystemOutcome>;
    async fn verify(&self, request: &SystemRequest) -> Result<SystemOutcome>;
}
```

Three invariants hold for every implementation, and are stated in the trait's module docs rather
than repeated per adapter:

1. **Nothing is executed through a shell.** Every command is argv.
2. **Nothing changes without `Confirmation::Confirmed`.**
3. **A capability that is not advertised is not attempted.** `require()` refuses *before* the
   machine is touched and names every missing capability at once.

## Capabilities are a claim about this machine

`Capability` has twelve variants (`package_search`, `package_info`, `package_install`,
`package_remove`, `package_upgrade`, `package_verification`, `transaction_history`, `rollback`,
`repository_management`, `offline_operations`, `system_generation_management`, `dry_run`). These
strings are the JSON contract: `nexa backend info --json` prints exactly them.

The set is computed, not constant:

- An unprivileged process gets search and info but never install, remove, upgrade or repository
  management. A test asserts this for all seven managers.
- `rollback` is claimed by `nix` alone. Nix generations are performed by `nexa rollback`; dnf and
  zypper have an undo of their own (`dnf history undo`, `zypper rollback`), but `SystemBackend` has
  no rollback method and no spec records the history or undo command, so the capability is withheld
  until a code path can reach it (D-043). A test asserts the exact list.
- `dry_run` is claimed only where a real flag exists. xbps has no simulation mode Nexa trusts, so it
  does not claim one.
- `system_generation_management` belongs to `nix` alone.

A backend that cannot do something says so. None of these is a defect; claiming otherwise would be.

## The types

| Type | Meaning |
| --- | --- |
| `SystemPackage { name, version, architecture, summary, installed, origin }` | A package *as the distribution's manager describes it*. `name` is the manager's own name: `python3-requests` on Debian and `python-requests` on Fedora are different strings for the same software, which is exactly why a native variant names its backend. |
| `SystemRequest { packages, confirmation }` | What to do, and whether the user has agreed to it. |
| `SystemOutcome { installed, removed, unchanged, applied, messages }` | What was done, and what the manager said. `applied` is always false for `PlanOnly`. |
| `HealthReport { backend, usable, version, locked, privileged, problems }` | The answer to "is this backend usable here, and if not why". |
| `ProgressEvent` / `ProgressSink` | Stage messages while a change runs. |

## The rejection vocabulary

Variant selection (`nexa-resolver`'s `select`) produces a `Rejection` for every candidate that did
not fit, and the list is the explanation `nexa info` prints:

| Rejection | When |
| --- | --- |
| `Platform` | the variant's `systems` does not include this machine |
| `Distribution` | the variant names distributions and this is not one of them |
| `DistroVersion` | the distribution is older than required |
| `Libc` | glibc vs musl mismatch |
| `BackendUnavailable` | the backend is not installed, with the reason `discover` gave |
| `MissingCapability` | the backend is usable but cannot do what the source needs; **every** missing capability is named at once, so the user does not discover the second after fixing the first |
| `NotInSource` | the backend looked and the package is not there |
| `SourcePresence` | the package is installed and the request requires the opposite |

`NoVariant` carries the joined explanations; `PlatformMismatch` is a distinct error when *every*
candidate failed on `Platform`, because "wrong architecture" deserves a different message from
"nothing fits".

## How a native adapter is built

```
ManagerSpec (data)  ──► Engine (frame)  ──► ManagerBackend (SystemBackend)
   argv, locks,            spawn, timeout,        capability list,
   dialect, caps           journal, errors         parsing, outcomes
```

Adding an eighth manager means adding one `Spec` to `manager.rs` and nothing else. The tests that
keep that honest:

- every program any command runs must appear in `required`, and every `required` program must be
  used by some command (so a typo cannot hide, and a dead requirement cannot linger);
- no program or argument may look like shell syntax;
- `install` runs the primary program;
- lock paths are absolute;
- the listing dialect is the documented one for that manager;
- dry run is claimed by exactly the managers that have a real flag, and `rollback` by none of them;
- the argv of a real invocation is recorded by a `/bin/sh` fake and asserted, per manager.

## Errors

`BackendError` carries the vocabulary a caller can act on:

| Variant | Meaning |
| --- | --- |
| `MissingCapabilities` | this backend cannot do that, listing all of them |
| `Busy` | a lock file exists; wait, or cancel the other operation |
| `PermissionDenied` | needs root; says what to run instead |
| `Unsupported` | the manager has no such feature (e.g. no dry run) |
| `NotInstalled` | the program is missing, with a hint |
| `CommandFailed { program, args, code, stderr }` | the manager said no; the tail of its stderr is included |
| `Timeout` | the command outlived its budget |
| `PlatformMismatch` | no variant fits this machine's system/libc |
| `NoVariant` | no variant fits, with every rejection explained |
| `Inconsistent` | the integration is broken (e.g. an empty argv reached the runner) |

## Stability

`nexa backend info --json` and `nexa platform --json` are documented JSON contracts, covered by
integration tests that assert field presence and value shapes (`apps/nexa-cli/tests/platform.rs`),
and by the container matrix, which parses the same JSON on eight distributions. Renaming a field is
a breaking change and needs a migration note; adding a field is not.
