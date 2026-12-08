# nexa-state

The **local, disposable** bookkeeping database. It is not a source of truth about what is
installed — the Nix backend is. It records *what Nexa did*, so the CLI can show history,
resume/repair operations and detect drift.

- SQLite via `rusqlite` (bundled SQLite, no system dependency).
- Versioned migrations in `migrations/`, applied in a transaction, recorded in
  `schema_migrations`. A database newer than the binary is refused, never downgraded.
- WAL mode, `foreign_keys=ON`, `busy_timeout` for concurrent CLI invocations.
- Corruption is detected (`PRAGMA integrity_check`) and reported with a recovery path; the
  store can be rebuilt from the backend, so recovery never means inventing state.
- Operations are append-only: `operations` rows are never updated in place, only
  transitioned through explicit status columns.

Tables: `repositories`, `package_cache`, `operations`, `operation_items`, `profiles`,
`generations`, `trusted_metadata`, `diagnostics`.
