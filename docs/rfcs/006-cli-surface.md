# RFC-006 - CLI surface and command gating

**Status:** accepted · `nexa-cli` not yet implemented

## Problem

A package manager's CLI is its contract. Shipping commands that print "not implemented yet", or
that print plausible-looking fake output, destroys trust in every other command.

## Design

A command appears only when its library support exists and is tested. The planned surface:

| Command | Requires |
| --- | --- |
| `search`, `info` | repository + resolver (done) |
| `install`, `remove`, `upgrade` | resolver + transaction + backend (done) |
| `list`, `history` | state store + backend (done) |
| `rollback` | backend rollback + state (done) |
| `verify`, `clean` | backend verify/gc + state (done) |
| `doctor` | profiles drift + state integrity + backend identity (done) |
| `repo list/add/remove`, `sync` | remote repository + state records (done) |
| `deps tree` | resolver graph (done) |
| `profile list/show` | profiles (done) |
| `system generations/rollback` | NixOS module (Phase 8) |
| `build`, `test`, `lint`, `publish` | `nexa-build` / `nexa-publish` (Phase 9) |

Conventions: kebab-case subcommands, `--json` for machine output, `--dry-run` wherever a plan
exists, exit codes `0` success, `1` user error, `2` usage error, `3` internal error. Progress goes
to stderr, results to stdout, so `nexa search foo | grep` works.

## Rejected alternatives

- **Stub commands behind `unimplemented!()`.** Users script against them and get a panic.
- **A daemon with a socket API first.** The CLI is the smallest useful surface; a daemon adds
  lifecycle and security questions the product does not need yet.
- **Interactive TUI now.** It multiplies the surface to keep stable before the core is proven.

## Consequences

The CLI is thin: each command parses arguments, calls one library entry point, formats the
result. Business logic in the CLI would be untestable and would have to be duplicated by the GUI.
