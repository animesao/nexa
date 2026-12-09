# Multi-source package system — milestone report

**Verdict: FOUNDATION AND THREE SOURCES DELIVERED; SEVEN ITEMS NOT IMPLEMENTED AND NAMED.**

This report covers the multi-source milestone only. The previous milestone's evidence is unchanged
and still stands (`REPORT-LIVE.md`).

## 1. What was asked, and what actually happened

The brief asked for one package manager over several ecosystems, with a source-adapter layer, four
new sources, a Nexa catalogue with trust levels, unified commands, an index generator, update
automation, developer docs and a full test suite — delivered without rewriting what already worked.

What exists now, at the head of `arena/dbef1378-nexa`:

* `nexa-source` — the third contract the tree was missing (identity, capabilities, models, the
  `Adapter` trait, the `Registry`, a `Runner` seam, digest verification).
* `nexa-source-nix` — Nixpkgs.
* `nexa-source-aur` — the AUR, with review and a build that cannot be planned as root.
* `nexa-source-github` — GitHub Releases with real asset selection.
* `nexa-source-catalogue` — any Nexa repository, trust derived from evidence.
* `nexa source list|info|search` — the layer is observable and honest about absences.

What does **not** exist, and is advertised nowhere: unified cross-source `install`/`remove`/
`upgrade`, `check-updates`, the catalogue index generator, `package validate`, safe archive
extraction, portable-app ownership and rollback, clean-chroot AUR builds, upstream update
automation, and a trust-prompting `repo add`.

The full per-item table is in `docs/sources/status.md`. It is the authoritative list.

## 2. How each claim is backed

Every statement below is tied to a test that fails if the behaviour breaks, and to a green CI run.

| Claim | Test |
|---|---|
| A source never reaches a capability it does not claim | `adapter::tests::an_operation_a_source_never_claimed_is_unsupported_not_a_panic`; `nixpkgs.rs::the_adapter_claims_only_what_it_implements` |
| `nixpkgs:firefox`, `pacman:firefox` and `aur:firefox` are three packages | `identity::tests::the_same_name_in_two_sources_is_two_packages` |
| A bare or misspelled source is refused, not guessed | `identity::tests::a_native_name_without_its_manager_is_refused` |
| An untrusted source cannot be installed from without a flag | `model::tests::an_untrusted_candidate_says_what_to_do_about_it`; `apps/nexa-cli/tests/sources.rs` (asserts the mapping in emitted JSON) |
| The AUR is untrusted by construction; a root build is refused | `nexa-source-aur` `a_plan_refuses_root_before_anything_else`, `a_plan_refuses_without_consent` |
| The AUR review finds privileged lines, missing checksums and `SKIP` | `review.rs::a_privileged_command_is_found_and_flagged`, `skip_counts_as_no_checksum` |
| A `.pkg.tar.zst` is never unpacked as a tarball | `model::tests::a_format_is_recognised_from_the_longest_suffix` |
| An aarch64-only release is never installed on x86_64 | `assets.rs::a_binary_for_another_machine_is_never_selected` |
| glibc versions compare numerically (2.9 < 2.35) | `assets.rs::version_comparison_is_numeric_not_lexicographic` |
| A GitHub token cannot be printed | `github::tests::a_token_cannot_be_printed` |
| A download is refused when its digest does not match | `download::tests::a_mismatch_is_refused_with_both_digests` |
| "No digest" is not "verified" | `download::tests::no_published_digest_is_not_verified` |
| A catalogue calling itself official without a key is unsigned | `catalogue::tests::a_repository_that_declares_itself_official_without_a_key_is_unsigned` |
| The three `nix search --json` shapes parse; a fourth is refused | `parse::tests::*` |

CI: `check-test-clippy` (build + workspace tests + `clippy -D warnings` + `rustfmt --check`) and
`aarch64 (build and test)`, green at `7a9c85a`.

## 3. Defects found during this milestone, and what they were

The sandbox has no Rust toolchain, so CI was the compiler. Seventeen red runs, each fixed and
re-verified. The ones that were *design* errors rather than typos are worth naming, because each was
found by a test written before the code worked:

* `native:hello` parsed into a catalogue *called* "native" — the exact confusion the crate exists to
  prevent. Now `NativeWithoutBackend`, and an unknown prefix is refused.
* `.pkg.tar.zst` matched the `.tar.zst` rule, so a pacman package would have been unpacked as a
  tarball with its `.PKGINFO` discarded. Longest suffix wins now.
* An adapter claimed `download` with nothing behind it. The compiler caught it (an unread field);
  the fix was to implement it, which is where the `Downloaded`-carries-its-digest shape came from.
* `source search` blocked on a runtime from inside the runtime and panicked. Caught by the
  end-to-end test, which is the only place it would have shown.
* A test asserted that arguments contain no spaces; the real invariant is that the vector is never
  joined and re-split. The test was wrong and was corrected rather than the code.

## 4. What this milestone did **not** do, and would need before it could

| Item | Why it is not done | What it needs |
|---|---|---|
| Unified `install`/`remove`/`upgrade` from any source | Routing an artifact install through the ledger, the plan and the confirmation path is a transaction-design change touching `nexa-exec`, `nexa-state` and every install path | a design pass on how a portable install is recorded, verified and rolled back |
| `nexa check-updates` | Needs `list_installed` per source plus an artefact loader that keeps the HTTP client alive | source adapters that can enumerate what they installed |
| Catalogue index generator | A different deliverable from `nexa publish` (scale, sharding, ETag); it would be a new crate | a format decision for sharded indexes |
| `package validate` | Validation exists inside `nexa-manifest` and `nexa publish`; a command wrapper is small but was not written | — (small) |
| Safe tar/zip extraction | Needs a hardened extractor; the brief forbids unnecessary dependencies and this is the kind of code that must not be hand-rolled casually | a reviewed design (path traversal, symlinks, hardlinks, size caps) |
| Portable ownership and rollback | Depends on the two rows above | — |
| Clean-chroot AUR builds | Needs `devtools`/`systemd-nspawn`; cannot run unprivileged in CI, so it could not be verified there | a documented, unverified-by-CI path, or a privileged runner |
| Upstream update automation (PRs) | Not started | a scheduled workflow plus a diff-and-propose tool |
| TUF verification inside the catalogue adapter | The security path exists in `nexa-security`; wiring it to `nexa-source-catalogue` was not reached | one integration point |

## 5. Things a reader should not conclude

* **That these sources work against the real world.** They work against recorded shapes and scripted
  tools. No `nix`, `makepkg`, GitHub API or signed catalogue was contacted.
* **That the AUR can install.** It can search, review and refuse. It cannot build or install yet.
* **That `nexa search` uses sources.** It still reads only the configured registry. `nexa source
  search` is the cross-source command, and it is separate on purpose until resolution is unified.
* **That the catalogue trust level implies verification.** The level decides consent. Whether the
  bytes are authentic is still the TUF path's job, and that path is not yet consulted here.
