#!/usr/bin/env bash
# nexa-linux bot — automated package database maintainer.
#
# This script regenerates the shared Nexa package database indexes
# (stable/index.json and testing/index.json) and pushes them back to the
# repository with proper rebase handling to avoid non-fast-forward errors.
#
# Usage:
#   ./nexa-bot.sh [--channel stable|testing|all] [--no-push]
#
# Environment:
#   GIT_USER_NAME   (default: nexa-bot)
#   GIT_USER_EMAIL  (default: nexa-bot@users.noreply.github.com)
#   GITHUB_TOKEN    (required for push)

set -euo pipefail

CHANNEL="${1:-all}"
NO_PUSH="${2:-0}"
GIT_USER_NAME="${GIT_USER_NAME:-nexa-bot}"
GIT_USER_EMAIL="${GIT_USER_EMAIL:-nexa-bot@users.noreply.github.com}"

REPO_ROOT="$(git rev-parse --show-toplevel)"
cd "$REPO_ROOT"

die() {
    echo "nexa-bot: error: $*" >&2
    exit 1
}

log() {
    echo "nexa-bot: $*"
}

# ---------------------------------------------------------------------------
# Configure git identity
# ---------------------------------------------------------------------------
git config user.name "$GIT_USER_NAME"
git config user.email "$GIT_USER_EMAIL"

# ---------------------------------------------------------------------------
# Ensure we are on main and up to date
# ---------------------------------------------------------------------------
log "Ensuring we are on main and up to date with origin"
git checkout main 2>/dev/null || git checkout -b main origin/main
git fetch origin main
git rebase origin/main || {
    log "Rebase conflict detected — attempting automatic resolution"
    git checkout --theirs stable/index.json testing/index.json 2>/dev/null || true
    git add stable/index.json testing/index.json 2>/dev/null || true
    git rebase --continue || {
        log "Rebase could not be resolved automatically — aborting"
        git rebase --abort
        die "manual intervention required"
    }
}

# ---------------------------------------------------------------------------
# Generate indexes
# ---------------------------------------------------------------------------
generate_channel() {
    local channel="$1"
    log "Generating index for channel: $channel"
    python3 scripts/generate-index.py \
        --repo-root . \
        --channel "$channel" \
        --output "$channel/index.json"
}

case "$CHANNEL" in
    stable)
        generate_channel stable
        ;;
    testing)
        generate_channel testing
        ;;
    all)
        generate_channel stable
        generate_channel testing
        ;;
    *)
        die "unknown channel: $CHANNEL (use stable, testing, or all)"
        ;;
esac

# ---------------------------------------------------------------------------
# Commit and push
# ---------------------------------------------------------------------------
if git diff --cached --quiet && git diff --quiet; then
    log "No changes to commit — indexes are up to date"
    exit 0
fi

log "Committing index changes"
git add stable/index.json testing/index.json
git commit -m "docs: regenerate package database index"

if [ "$NO_PUSH" = "1" ]; then
    log "Commit created (push skipped via --no-push)"
    exit 0
fi

log "Pushing to origin/main"
# Retry loop: rebase before push, and if push is rejected with non-fast-forward,
# rebase again and retry once.
MAX_PUSH_RETRIES=2
for attempt in $(seq 1 "$MAX_PUSH_RETRIES"); do
    # Rebase right before push to handle any concurrent pushes
    if ! git pull --rebase origin main; then
        if [ -d "$(git rev-parse --git-path rebase-merge)" ] || [ -d "$(git rev-parse --git-path rebase-apply)" ]; then
            log "Pre-push rebase conflict (attempt $attempt) — resolving automatically"
            git checkout --theirs stable/index.json testing/index.json 2>/dev/null || true
            git add stable/index.json testing/index.json 2>/dev/null || true
            if ! GIT_EDITOR=true git rebase --continue; then
                log "Pre-push rebase failed — manual intervention required"
                git rebase --abort 2>/dev/null || true
                die "manual intervention required"
            fi
        else
            die "pre-push rebase failed"
        fi
    fi

    if git push origin HEAD:main 2>&1; then
        log "Done — indexes pushed to origin/main"
        break
    else
        log "Push rejected on attempt $attempt — will rebase and retry"
        if [ "$attempt" -eq "$MAX_PUSH_RETRIES" ]; then
            die "Push failed after $MAX_PUSH_RETRIES attempts — remote main is advancing faster than we can rebase"
        fi
    fi
done
