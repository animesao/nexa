# nexa-resolver

Turns "install firefox" into an explicit, ordered **plan**.

## What is resolved here, and what is not

Nexa does **not** re-implement Nix's dependency solver. Build and runtime dependencies of a
package are resolved by Nix from pinned inputs, which is both correct and fast. Nexa resolves
the layer *above* that:

- which repository/channel/version satisfies a request for a system;
- Nexa-level dependency edges declared in manifests (`runtime`, `optional`, `conflict`);
- conflicts between the requested set and the installed set;
- ordering (dependencies before dependants) and duplicate elimination;
- reproducibility checks (every requested package's build inputs are pinned).

This is a real graph algorithm over manifest metadata, not a stub: cycles are detected and
reported with the cycle path, version requirements are evaluated with `semver`, and conflicts
are checked both against the plan and against what is installed.

## Plan shape

```
Plan { steps: Vec<Step> }
Step::Install { id, version, entry, reason }
Step::Upgrade { id, from, to, entry }
Step::Keep    { id, reason }        // already satisfied
```

`Plan::explain()` renders the same information the CLI prints in `--dry-run`.
