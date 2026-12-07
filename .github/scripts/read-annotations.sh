#!/usr/bin/env bash
# Developer helper: print CI annotations for a commit (used from the dev sandbox).
set -uo pipefail
sha="${1:?commit sha}"
repo="${2:-animesao/nexa}"
for id in $(gh api "repos/$repo/commits/$sha/check-runs" --jq '.check_runs[] | select(.conclusion=="failure") | .id'); do
  gh api "repos/$repo/check-runs/$id/annotations" --paginate --jq '.[] | "== \(.title)\n\(.message)"'
done
