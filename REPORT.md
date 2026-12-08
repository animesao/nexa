# Nexa — work report

Branch `arena/dbef1378-nexa`, HEAD `b1a141e`, 296 commits on top of `ea59259` (`main`).
PR #1 was merged earlier; this branch continues past that merge.

## 1. What was verified, and by what

Nothing in this report is a local claim: there is no Rust or Nix toolchain in the sandbox, so CI is
the only authority. The state at `b1a141e`:

| Workflow | Run | Result |
| --- | --- | --- |
| `CI` (fmt, check, test, clippy `-D warnings`) | `47989344529` | **success** |
| `Nix` — `nix syntax` | `47988682493` | **success** |
| `Nix` — `nixos module evaluation` | `47988682493` | **success**, 24/24 cases |
| `Nix` — `nixos VM test` | `47988682493` | **success**, machine booted |

The last `Nix` run before the docs commit was green in all three jobs; the docs commit
(`b1a141e`) touched only Markdown, so the Nix workflow did not re-run for it, and `CI` for that
commit is green.

## 2. The starting point of this stretch

Rust was already green. The Nix `module-eval` job was red at 20/24 cases, and two earlier attempts
to fix it had failed for reasons that turned out to be about *how the failures were reported*, not
about the module.

## 3. Why the module evaluation was red, in order

1. **A missing `};`** in one case body — pure syntax, found by rewriting the workflow's parse step to
   write a log and annotate it instead of failing silently.
2. **Four expectation bugs**, all in the test file, not the module: an enabled repository needs
   *two* separate assertion failures to be fully checked; the plain-attrset descriptor has to be
   compared as strings; the declaration is rendered with `[ "a", "b" ]` spacing; and — the one that
   mattered — `!(hasInfix "cache = " text)` also matched `use_cache = true`, so a correct
   declaration failed its own test.
3. **Two cases threw instead of returning a verdict**, and the JSON report only said "the case
   itself threw". The fix was to expose a second, un-`tryEval`'d attribute and have CI re-evaluate
   *only the failing cases* through it, so the trace survives. That turned a one-line verdict into
   `assertion '(! ((lib).hasInfix "cache = " text))' failed` and
   `an integer with value '124' is not equal to an integer with value '1'` — both real bugs in the
   test, immediately fixable.
4. **`an integer with value '124'`** is the interesting one: a real NixOS system already has 124
   packages in `environment.systemPackages`. "The module added exactly one package" can never be
   true there; the correct assertion is membership of the module's own resolved path.

## 4. The structural fix behind (2)

The tests resolved package descriptors out of a `pkgs.runCommand` output. That cannot work: the
module uses `builtins.pathExists`, and an unrealised derivation's output does not exist during
evaluation. Every system-package case therefore failed for a reason unrelated to the module.

The repository now ships fixture directories in the tree — `nix/tests/fixtures/repository/` with
`hello`, `other`, `plain` (a plain attribute set) and `broken` (no `package` attribute) — and
`nix/tests/fixtures/vm-repository/packages/greeting/`. Nix copies a source path into the store
itself, so the tests exercise the exact code path a real mirror takes, without an import-from-
derivation.

## 5. The module's contract, as it now is

- **Options:** `enable`, `channel` (`stable|testing|edge`), `repositories` (id → URL),
  `enabledRepositories`, `systemPackages`, `repositoryRoot`, `cache`, `useCache`, `allowRebuild`,
  `systems`, `package` (no default), `diagnostics`.
- **One file written:** `/etc/nexa/system.toml`. No service, no timer, nothing running as root.
- **Descriptor forms:** `{ }: …`, `{ pkgs }: …` (arity read via `builtins.functionArgs`), or a plain
  attribute set. Missing file or missing `package` is a `throw` naming the package id.
- **Additive only:** `environment.systemPackages` and `nix.settings.substituters` are both extended
  with `lib.mkAfter`, so enabling Nexa can never remove a user's package or substituter.
- **Deliberately absent:** a `trusted-public-keys` entry for `cache`. A key that arrives with the
  thing it authenticates authenticates nothing.
- **TOML:** hand-written for the module's fixed flat field set, because `lib.generators.toTOML` does
  not exist in nixpkgs 24.11.

## 6. The VM test

It had three faults, all of which would have been invisible without running it:

1. It passed an unrealised derivation as `repositoryRoot` (same `pathExists` problem as the
   evaluation tests).
2. It used `inherit (if cli == null then { } else { … }) package diagnostics;` — `inherit` cannot
   destructure a conditional.
3. It interpolated `testScript` with `${if … then ''"machine.succeed(…)"'' …}`, which quoted Python
   code *as a string literal*. The type checker caught it: `testScriptWithTypes:79: invalid syntax`.

And one wrong assertion: it expected `/nix/var/nix/profiles/system` to be a generation link, which a
harness-booted test node does not have (no `nixos-rebuild switch` ever ran). It now asserts on
`/run/current-system`, the system the machine actually booted. The VM job now runs on every push
that touches `nix/**` rather than `workflow_dispatch` only, because "the test exists" and "the test
has been run" are different claims.

## 7. What the VM test proves

A machine configured with `services.nexa` boots with:
- the declared package present and executable at `/run/current-system/sw/bin/nexa-greeting`;
- `/etc/nexa/system.toml` containing `system_packages`, `greeting`, `enabled_repositories` and
  `allow_rebuild = false`;
- `/run/current-system` pointing into the store, with `sw/bin` present;
- **no** Nexa service or unit anywhere in `systemctl list-units --all`;
- no `nexa` binary on `PATH`, because this tree builds none (that assertion is the tripwire for the
  day `pkgs.nexa` exists).

## 8. Documentation brought in line with the code

- `docs/rfcs/010-nixos-integration.md` — rewritten from "accepted, partially implemented" to
  accepted and implemented. It now documents the shipped option set and, explicitly, what the
  original sketch proposed and why each piece was dropped (per-repository `rootKeyId`, `confirm`
  flags, `--flake` evaluation, a systemd diagnostics timer).
- `docs/architecture/nixos-integration.md` — the `lib.generators.toTOML` claim is gone (replaced by
  the true reason for the hand-written writer), `--rollback switch` is corrected to
  `nix-env --set` + `nixos-rebuild switch`, and the "not evaluated in CI" section is replaced by a
  description of the three real jobs.
- `DECISIONS.md` — **D-027 … D-031** added: build-record-bound publication; one output per package
  with `require_inside()`; descriptors as signed TUF targets; `package` with no default plus the
  `diagnostics` throw; rollback through `nix-env --set`.
- `README.md`, `ROADMAP.md` (Phase 8 now done), `CHANGELOG.md` — the "not evaluated in CI" claim is
  removed everywhere it appeared, and the known-gaps list was rewritten so it names gaps that are
  still real.

## 9. Things that are still not done

- No `pkgs.nexa` derivation. `services.nexa.package` has no default; `diagnostics = true` without it
  throws (D-030).
- `nexa system rebuild --apply` and `rollback --apply` are exercised at the unit and CLI level, but
  no CI run performs an actual `nixos-rebuild switch`; the VM boots and inspects, it does not switch.
- No multi-repository merge policy, no delegated TUF targets, no HTTPS publish transport.
- `nexa-build` and the builder tooling do not exist.
- The Nix workflow has no nixpkgs lock file (no flake, by D-024); it sets `nix_path` to
  `nixos-24.11` and says so rather than implying a pin.

## 10. Mistakes worth recording

- **Editing a Nix file with repeated `str.replace` produced a file with a duplicated block** (two
  `results =` keys, and later two `failed =` bindings). The syntax job caught it as
  `attribute 'results' already defined`. Lesson applied: after a structural edit the tail of the
  file was rewritten wholesale rather than patched further.
- **The first "give each failing case a trace" attempt used one derivation per case.** That cannot
  work: an evaluation trace is produced *during evaluation*, and a derivation only runs after
  evaluation succeeded. The working design re-evaluates the failing case in a separate
  `nix-instantiate --eval` call.
- Mangled `''`/`"` quoting inside Nix strings repeatedly produced literal `\"` or Python string
  literals. Both were caught by `nix-instantiate --parse` / the test type checker, never by
  inspection.

## 11. Numbers

- 24 module-evaluation cases: 21 via `lib.evalModules` with stubbed NixOS options, 3 via a full
  `nixpkgs.lib.nixosSystem`.
- 5 fixture descriptors in the tree (`hello`, `other`, `plain`, `broken`, `greeting`).
- 31 decisions recorded (D-001 … D-031), 10 RFCs.
- Rust tests unchanged from the green baseline: signing 16, publish-core 13, sync 16, system 22,
  CLI `cli.rs` 20 / `sync.rs` 5 / `system.rs` 14 / `publish.rs` 14.

## 12. Final state

Both workflows green at `b1a141e`. The NixOS integration is no longer "written and reviewed"; it is
evaluated against real nixpkgs 24.11 in 24 cases and booted in a real VM, and the documentation says
what the code does — including where it stops.
