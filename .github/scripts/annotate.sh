#!/usr/bin/env bash
# Turn a build log into GitHub check annotations so diagnostics remain readable even
# when raw job logs are not reachable from the development sandbox.
# Usage: annotate.sh <logfile> <label>
set -uo pipefail
log="${1:?log file required}"
label="${2:-build}"
[ -f "$log" ] || exit 0

# Strip ANSI escapes and the GitHub log prefix.
clean=$(mktemp)
sed -E 's/\x1b\[[0-9;]*[a-zA-Z]//g; s/^[0-9T:.-]+Z //' "$log" > "$clean"

# Emit the first N lines that look like diagnostics, chunked so each annotation stays
# well under GitHub's 64 KiB limit.
{
  # The headline first: nix and cargo both print the error itself near the message that names it,
  # and the long "while evaluating" traces afterwards are what makes a raw tail unreadable.
  grep -nE '^(error|warning)(\[|:)|^error: |^\s*error: ' "$clean" | head -n 40
  echo "---- our files ----"
  grep -nE '/home/runner/work/nexa/nexa/[^:]+:[0-9]+:[0-9]*' "$clean" \
    | grep -vE '^\s*[0-9]+:\s+[0-9]+\|' | head -n 40
  echo "---- diagnostics ----"
  grep -nE '^(error|warning)(\[|:)|^\s+-->|^\s+= (note|help)|^Diff in|^-{3}|^\+{3}' "$clean" \
    | head -n 300
  echo "---- failing tests ----"
  sed -n '/^failures:$/,$p' "$clean" | grep -vE '^\s*(Compiling|Downloading|Downloaded|Locking|Updating)' | head -n 120
  echo "---- tail ----"
  tail -n 120 "$clean"
} | awk 'BEGIN{RS=""} {print}' | head -c 500000 > "${clean}.annot"

python3 - "$label" "${clean}.annot" <<'PY'
import sys, pathlib
label, path = sys.argv[1], sys.argv[2]
text = pathlib.Path(path).read_text(errors="replace")
# GitHub truncates a single annotation at 4 KiB; chunk below that so a compiler error is
# readable in the check summary instead of being cut off mid-message.
chunk = 3500
lines = text.splitlines()
cur = []
size = 0
chunks = []
for line in lines:
    if size + len(line) + 1 > chunk:
        chunks.append("\n".join(cur)); cur = []; size = 0
    cur.append(line); size += len(line) + 1
if cur:
    chunks.append("\n".join(cur))
for i, c in enumerate(chunks[:80]):
    body = c.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
    print(f"::error title={label} part {i+1}::{body}")
PY
