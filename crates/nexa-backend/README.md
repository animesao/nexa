# nexa-backend

Defines **what a package backend must be able to do**, and nothing about how.

- `behaviour.rs` — the `PackageBackend` trait (install, remove, generations, rollback,
  store verification, realisation of derivations).
- `model.rs` — backend-neutral domain types (store paths, profile references,
  generations, realisation reports).
- `process.rs` — a supervised child-process runner with timeouts, cancellation and
  structured errors. Every external command in Nexa goes through it, so argument
  passing is always vector-based (never shell concatenation).
- `error.rs` — `BackendError`.

The first implementation is `nexa-backend-nix`. A future dpkg/rpm backend only has to
implement this crate's trait; nothing above it changes.
