#!/usr/bin/env sh
# Nexa setup wizard — first-time configuration
#
# Guides the user through:
#   1. Detecting the distribution and system
#   2. Connecting to the official Nexa repository
#   3. (Optional) Setting up a personal repository for publishing packages
#   4. Configuring TUF trust keys
#   5. Verifying everything works
#
# Usage:
#   sh scripts/setup-wizard.sh
#
# This is an example script. The real `nexa setup` command is implemented
# in the nexa-cli Rust crate.

set -eu

say() { printf '%s\n' "$*"; }
err() { printf 'setup: error: %s\n' "$*" >&2; }

# ---------------------------------------------------------------------------
# Step 0: Detect distribution
# ---------------------------------------------------------------------------
say "=== Nexa Setup Wizard ==="
say ""

if [ -f /etc/os-release ]; then
    # shellcheck disable=SC1091
    . /etc/os-release
    DISTRO="${PRETTY_NAME:-$NAME}"
    DISTRO_ID="${ID:-unknown}"
else
    DISTRO="unknown"
    DISTRO_ID="unknown"
fi

say "Detected distribution: $DISTRO ($DISTRO_ID)"

# ---------------------------------------------------------------------------
# Step 1: Connect to official Nexa repository
# ---------------------------------------------------------------------------
say ""
say "Step 1: Connect to the official Nexa repository"
say ""

ROOT_KEY_FP="a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2"
REPO_URL="https://packages.nexa.dev/"

say "Official repository: $REPO_URL"
say "Root key fingerprint: $ROOT_KEY_FP"
say ""

if command -v nexa >/dev/null 2>&1; then
    say "Adding official repository..."
    nexa repo add nexa-official "$REPO_URL" --root-key "$ROOT_KEY_FP" || {
        err "failed to add repository; check the fingerprint and try again"
        exit 1
    }
    say "Synchronizing..."
    nexa sync nexa-official || {
        err "failed to synchronize; check your network and try again"
        exit 1
    }
    say "Official repository connected and synced."
else
    say "NOTE: 'nexa' binary not found on PATH."
    say "Install it first: curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh"
    say "Then re-run this wizard."
    exit 1
fi

# ---------------------------------------------------------------------------
# Step 2: Optional — set up personal repository for publishing
# ---------------------------------------------------------------------------
say ""
say "Step 2: Set up your own repository for publishing packages (optional)"
say ""
say "If you are a developer and want to publish your own packages so others"
say "can install them with 'nexa install <your-package>', answer yes."
say ""
printf "Create your own repository? [y/N]: "
read -r CREATE_REPO || true

if [ "$CREATE_REPO" = "y" ] || [ "$CREATE_REPO" = "Y" ]; then
    say ""
    printf "Repository URL (https://your-server/your-repo/): "
    read -r REPO_URL || true

    if [ -z "$REPO_URL" ]; then
        err "repository URL is required; skipping personal repository setup"
    else
        printf "Repository name: "
        read -r REPO_NAME || true
        REPO_NAME="${REPO_NAME:-my-repo}"

        printf "Root key fingerprint for $REPO_NAME: "
        read -r ROOT_KEY || true

        if [ -z "$ROOT_KEY" ]; then
            err "root key fingerprint is required; skipping"
        else
            nexa repo add "$REPO_NAME" "$REPO_URL" --root-key "$ROOT_KEY" || {
                err "failed to add personal repository"
            }
            nexa sync "$REPO_NAME" || {
                err "failed to synchronize personal repository"
            }
            say "Personal repository '$REPO_NAME' connected and synced."
        fi
    fi
else
    say "Skipping personal repository setup."
fi

# ---------------------------------------------------------------------------
# Step 3: Verify setup
# ---------------------------------------------------------------------------
say ""
say "Step 3: Verify setup"
say ""

say "Running 'nexa doctor'..."
if command -v nexa >/dev/null 2>&1; then
    nexa doctor || {
        err "doctor reported problems; see output above"
        exit 1
    }
fi

say ""
say "Listing repositories..."
nexa repo list --json || true

say ""
say "=== Setup complete ==="
say ""
say "Next steps:"
say "  1. Search for packages:  nexa search <query>"
say "  2. Install a package:    nexa install <package>"
say "  3. Publish your package: see docs/development/adding-packages.md"
say ""
say "Configuration file: ~/.config/nexa/config.toml"
say "State directory:   ~/.local/state/nexa"
