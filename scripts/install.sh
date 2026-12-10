#!/usr/bin/env sh
# Nexa installer — works on any Linux distribution, then auto-installs Cardinal.
#
# Methods for nexa (tried in order, stops at first success):
#   1. Native package manager (apt, dnf, pacman, apk, xbps, zypper, emerge)
#   2. Pre-built static musl binary from GitHub Releases
#   3. Docker wrapper (ghcr.io/animesao/nexa)
#   4. Source build from this repository
#
# After nexa is installed, the script automatically:
#   - installs Nix (required by cardinal's nix backend)
#   - registers the Cardinal test repository
#   - syncs metadata
#   - installs cardinal
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh
#   sh install.sh --with-cardinal   # install nexa + Nix + cardinal (default)
#   sh install.sh --no-cardinal     # install nexa only
#   sh install.sh --help
#
# Environment overrides:
#   NEXA_VERSION   release tag (default: latest)
#   NEXA_PREFIX    install directory (default: /usr/local/bin, or ~/.local/bin)
#   NEXA_TARGET    target triple (default: detected from uname)
#   NEXA_INSECURE  set to 1 to skip digest verification
#   NEXA_METHOD    force one method: native|binary|docker|source
#   INSTALL_NIX    set to 0 to skip Nix installation
#   INSTALL_CARDINAL set to 0 to skip cardinal installation

set -eu

NEXA_VERSION="${NEXA_VERSION:-latest}"
NEXA_PREFIX="${NEXA_PREFIX:-}"
NEXA_TARGET="${NEXA_TARGET:-}"
NEXA_INSECURE="${NEXA_INSECURE:-0}"
NEXA_METHOD="${NEXA_METHOD:-}"
INSTALL_NIX="${INSTALL_NIX:-1}"
INSTALL_CARDINAL="${INSTALL_CARDINAL:-1}"

CARDINAL_REPO_ID="cardinal-test"
CARDINAL_REPO_URL="https://github.com/animesao/nexa/"
CARDINAL_TEST_REPO_DIR="contrib/nexa/test-repo"

die() {
    echo "install: error: $*" >&2
    exit 1
}

warn() {
    echo "install: warning: $*" >&2
}

note() {
    echo "install: note: $*"
}

need_cmd() {
    if ! command -v "$1" >/dev/null 2>&1; then
        die "required command not found: $1"
    fi
}

# ---------------------------------------------------------------------------
# Prefix resolution
# ---------------------------------------------------------------------------

resolve_prefix() {
    if [ -n "$NEXA_PREFIX" ]; then
        echo "$NEXA_PREFIX"
        return
    fi
    if [ -w /usr/local/bin ] 2>/dev/null || [ "$(id -u)" = "0" ]; then
        echo "/usr/local/bin"
    else
        echo "$HOME/.local/bin"
    fi
}

PREFIX="$(resolve_prefix)"

export PATH="$PATH:$PREFIX"

# ---------------------------------------------------------------------------
# Distribution detection
# ---------------------------------------------------------------------------

detect_distro() {
    if [ -f /etc/os-release ]; then
        # shellcheck disable=SC1091
        . /etc/os-release
        echo "$ID"
    elif [ -f /etc/lsb-release ]; then
        # shellcheck disable=SC1091
        . /etc/lsb-release
        echo "$DISTRIB_ID" | tr '[:upper:]' '[:lower:]'
    elif command -v apt-get >/dev/null 2>&1; then
        echo "debian"
    elif command -v dnf >/dev/null 2>&1; then
        echo "fedora"
    elif command -v pacman >/dev/null 2>&1; then
        echo "arch"
    elif command -v apk >/dev/null 2>&1; then
        echo "alpine"
    elif command -v xbps-install >/dev/null 2>&1; then
        echo "void"
    elif command -v zypper >/dev/null 2>&1; then
        echo "opensuse"
    elif command -v emerge >/dev/null 2>&1; then
        echo "gentoo"
    else
        echo "unknown"
    fi
}

DISTRO="$(detect_distro)"

# ---------------------------------------------------------------------------
# Architecture / target detection
# ---------------------------------------------------------------------------

detect_target() {
    if [ -n "$NEXA_TARGET" ]; then
        echo "$NEXA_TARGET"
        return
    fi
    need_cmd uname
    os="$(uname -s | tr '[:upper:]' '[:lower:]')"
    arch="$(uname -m)"
    case "$os" in
        linux)
            case "$arch" in
                x86_64|amd64) echo "x86_64-unknown-linux-gnu" ;;
                aarch64|arm64)  echo "aarch64-unknown-linux-gnu" ;;
                riscv64)        echo "riscv64gc-unknown-linux-gnu" ;;
                armv7l)         echo "armv7l-unknown-linux-gnueabihf" ;;
                ppc64le)        echo "powerpc64le-unknown-linux-gnu" ;;
                *) die "unsupported architecture: $arch" ;;
            esac
            ;;
        darwin)
            case "$arch" in
                x86_64|amd64) echo "x86_64-apple-darwin" ;;
                arm64)          echo "aarch64-apple-darwin" ;;
                *) die "unsupported architecture: $arch" ;;
            esac
            ;;
        *) die "unsupported operating system: $os" ;;
    esac
}

TARGET="$(detect_target)"

# ---------------------------------------------------------------------------
# Native package manager installation
# ---------------------------------------------------------------------------

install_native() {
    case "$DISTRO" in
        debian|ubuntu|linuxmint|pop)
            if command -v apt-get >/dev/null 2>&1; then
                echo "install: trying apt (Debian/Ubuntu family)"
                if apt-get update -qq 2>/dev/null && apt-get install -y -qq nexa 2>/dev/null; then
                    echo "install: nexa installed via apt"
                    return 0
                fi
                warn "apt: nexa package not available in repositories"
            fi
            ;;
        fedora|rhel|centos|alma|rocky)
            if command -v dnf >/dev/null 2>&1; then
                echo "install: trying dnf (Fedora/RHEL family)"
                if dnf install -y nexa 2>/dev/null; then
                    echo "install: nexa installed via dnf"
                    return 0
                fi
                warn "dnf: nexa package not available in repositories"
            fi
            ;;
        arch|manjaro|endeavouros)
            if command -v pacman >/dev/null 2>&1; then
                echo "install: trying pacman (Arch family)"
                if pacman -Sy --needed --noconfirm nexa 2>/dev/null; then
                    echo "install: nexa installed via pacman"
                    return 0
                fi
                warn "pacman: nexa package not available in repositories"
            fi
            ;;
        alpine)
            if command -v apk >/dev/null 2>&1; then
                echo "install: trying apk (Alpine)"
                if apk add nexa 2>/dev/null; then
                    echo "install: nexa installed via apk"
                    return 0
                fi
                warn "apk: nexa package not available in repositories"
            fi
            ;;
        void)
            if command -v xbps-install >/dev/null 2>&1; then
                echo "install: trying xbps (Void)"
                if xbps-install -Sy nexa 2>/dev/null; then
                    echo "install: nexa installed via xbps"
                    return 0
                fi
                warn "xbps: nexa package not available in repositories"
            fi
            ;;
        opensuse|sles|sles_sap)
            if command -v zypper >/dev/null 2>&1; then
                echo "install: trying zypper (openSUSE)"
                if zypper install -y nexa 2>/dev/null; then
                    echo "install: nexa installed via zypper"
                    return 0
                fi
                warn "zypper: nexa package not available in repositories"
            fi
            ;;
        gentoo)
            if command -v emerge >/dev/null 2>&1; then
                echo "install: trying emerge (Gentoo)"
                if emerge --ask=n nexa 2>/dev/null; then
                    echo "install: nexa installed via emerge"
                    return 0
                fi
                warn "emerge: nexa package not available in repositories"
            fi
            ;;
    esac
    return 1
}

# ---------------------------------------------------------------------------
# Pre-built binary from GitHub Releases
# ---------------------------------------------------------------------------

resolve_version() {
    if [ "$NEXA_VERSION" = "latest" ]; then
        need_cmd curl
        NEXA_VERSION="$(curl -fsS "https://api.github.com/repos/animesao/nexa/releases/latest" \
            | sed -n 's/.*"tag_name": "\([^"]*\)".*/\1/p')" \
            || die "could not determine latest release"
        [ -n "$NEXA_VERSION" ] || die "could not determine latest release"
    fi
    echo "$NEXA_VERSION"
}

install_binary() {
    version="$(resolve_version)"
    target="$TARGET"

    case "$target" in
        armv7l-*|powerpc64le-*)
            warn "pre-built binary for $target may not be available in GitHub Releases"
            warn "consider building from source: sh install.sh --source"
            ;;
    esac

    echo "install: nexa version $version for $target"

    # The release tag includes a leading 'v' (e.g. v0.1.6) but the artifact
    # filenames do not (e.g. nexa-0.1.6-x86_64-unknown-linux-gnu.tar.gz).
    # Strip the leading 'v' for artifact names but keep it for the URL path.
    version_no_v="${version#v}"
    url="https://github.com/animesao/nexa/releases/download/${version}/nexa-${version_no_v}-${target}.tar.gz"
    digest_url="https://github.com/animesao/nexa/releases/download/${version}/nexa-${version_no_v}-${target}.sha256"

    mkdir -p "$PREFIX"

    need_cmd curl
    need_cmd tar
    need_cmd sha256sum

    tmpdir="$(mktemp -d 2>/dev/null || mktemp -d -t nexa-install)"
    trap 'rm -rf "$tmpdir"' EXIT INT TERM HUP

    echo "install: downloading $url"
    curl -fsSL "$url" -o "$tmpdir/nexa.tar.gz" \
        || die "could not download $url"

    if [ "$NEXA_INSECURE" != "1" ]; then
        echo "install: verifying SHA-256 digest"
        curl -fsSL "$digest_url" -o "$tmpdir/nexa.tar.gz.sha256" \
            || die "could not download digest file"
        # Compare hashes directly: the .sha256 file names the original artifact,
        # but we saved it as nexa.tar.gz, so sha256sum -c would fail on name mismatch.
        expected_hash="$(awk '{print $1}' "$tmpdir/nexa.tar.gz.sha256")"
        actual_hash="$(sha256sum "$tmpdir/nexa.tar.gz" | awk '{print $1}')"
        if [ "$expected_hash" != "$actual_hash" ]; then
            die "digest verification failed: expected $expected_hash, got $actual_hash"
        fi
        echo "install: SHA-256 verified"
    else
        warn "digest verification skipped (NEXA_INSECURE=1)"
    fi

    tar -xzf "$tmpdir/nexa.tar.gz" -C "$tmpdir"

    # The tarball contains a directory named without the leading 'v'
    # (e.g. nexa-0.1.7-x86_64-unknown-linux-gnu/, not nexa-v0.1.7-...).
    install -m755 "$tmpdir/nexa-${version_no_v}-${target}/nexa" "$PREFIX/nexa" \
        || die "could not install to $PREFIX/nexa"

    echo "install: nexa installed to $PREFIX/nexa"

    if ! command -v nexa >/dev/null 2>&1; then
        note "$PREFIX may not be on your PATH"
        note "add this to your shell profile:"
        note "  export PATH=\"\$PATH:$PREFIX\""
    fi

    echo "install: run 'nexa --version' to verify"
}

# ---------------------------------------------------------------------------
# Docker wrapper
# ---------------------------------------------------------------------------

install_docker() {
    need_cmd docker

    image="ghcr.io/animesao/nexa:latest"
    if [ "$NEXA_VERSION" != "latest" ]; then
        image="ghcr.io/animesao/nexa:${NEXA_VERSION#v}"
    fi

    echo "install: pulling $image"
    docker pull "$image" || die "could not pull $image"

    mkdir -p "$PREFIX"

    tag="latest"
    if [ "$NEXA_VERSION" != "latest" ]; then
        tag="${NEXA_VERSION#v}"
    fi

    cat > "$PREFIX/nexa" <<EOF
#!/usr/bin/env sh
exec docker run --rm -i ghcr.io/animesao/nexa:${tag} "\$@"
EOF
    chmod +x "$PREFIX/nexa"

    echo "install: nexa docker wrapper installed to $PREFIX/nexa"
    echo "install: run 'nexa --version' to verify"
}

# ---------------------------------------------------------------------------
# Source build with cargo
# ---------------------------------------------------------------------------

install_source() {
    need_cmd cargo
    need_cmd git

    echo "install: building nexa from source"

    tmpdir="$(mktemp -d 2>/dev/null || mktemp -d -t nexa-install-src)"
    trap 'rm -rf "$tmpdir"' EXIT INT TERM HUP

    git clone --depth 1 https://github.com/animesao/nexa.git "$tmpdir/nexa" \
        || die "could not clone nexa repository"

    (cd "$tmpdir/nexa" && cargo build --release -p nexa-cli) \
        || die "cargo build failed"

    mkdir -p "$PREFIX"
    install -m755 "$tmpdir/nexa/target/release/nexa" "$PREFIX/nexa" \
        || die "could not install to $PREFIX/nexa"

    echo "install: nexa installed to $PREFIX/nexa (built from source)"

    if ! command -v nexa >/dev/null 2>&1; then
        note "$PREFIX may not be on your PATH"
        note "add this to your shell profile:"
        note "  export PATH=\"\$PATH:$PREFIX\""
    fi

    echo "install: run 'nexa --version' to verify"
}

# ---------------------------------------------------------------------------
# Nix installation (needed for nexa install <package> with nix backend)
# ---------------------------------------------------------------------------

install_nix() {
    if command -v nix >/dev/null 2>&1 || command -v nix-env >/dev/null 2>&1; then
        echo "install: Nix already present, skipping"
        return 0
    fi

    if [ "$INSTALL_NIX" != "1" ]; then
        note "Nix installation skipped (INSTALL_NIX=0)"
        return 0
    fi

    echo "install: installing Nix (required for nexa install <package>)"
    need_cmd curl

    # Nix single-user install does not work as root (it needs the nixbld group
    # and writes to /nix). As root we use the multi-user installer instead,
    # creating the nixbld group first if it does not exist.
    if [ "$(id -u)" = "0" ]; then
        if ! getent group nixbld >/dev/null 2>&1; then
            echo "install: creating nixbld group (required for multi-user Nix)"
            groupadd nixbld 2>/dev/null || true
        else
            # nixbld already exists; tell the Nix installer to reuse its GID
            nix_build_gid="$(getent group nixbld | cut -d: -f3)"
            echo "install: reusing existing nixbld group (GID $nix_build_gid)"
            export NIX_BUILD_GROUP_ID="$nix_build_gid"
        fi
        echo "install: installing Nix in multi-user mode (running as root)"
        nix_installer="$(mktemp 2>/dev/null || mktemp -t nix-installer)"
        curl -L https://nixos.org/nix/install -o "$nix_installer" \
            || die "could not download Nix installer"
        sh "$nix_installer" --daemon \
            || die "Nix multi-user installation failed"
        rm -f "$nix_installer"
        note "Nix installed system-wide. To use it in this shell, run:"
        note "  . /nix/var/nix/profiles/default/etc/profile.d/nix-daemon.sh"
        note "or log out and back in."
    else
        echo "install: installing Nix in single-user mode"
        curl -L https://nixos.org/nix/install | sh -s -- --no-daemon \
            || die "Nix installation failed"
        note "Nix installed. To use it in this shell, run:"
        note "  . $HOME/.nix-profile/etc/profile.d/nix.sh"
        note "or log out and back in."
    fi
}

# ---------------------------------------------------------------------------
# Cardinal auto-setup: register repo, sync, install
# ---------------------------------------------------------------------------

setup_cardinal() {
    if [ "$INSTALL_CARDINAL" != "1" ]; then
        note "Cardinal installation skipped (INSTALL_CARDINAL=0)"
        return 0
    fi

    if ! command -v nexa >/dev/null 2>&1; then
        warn "nexa not found on PATH, skipping Cardinal setup"
        note "make sure $PREFIX is on your PATH, then run:"
        note "  nexa repo add $CARDINAL_REPO_ID $CARDINAL_REPO_URL --trust-on-first-use"
        note "  nexa sync $CARDINAL_REPO_ID"
        note "  nexa install cardinal"
        return 0
    fi

    if ! command -v nix >/dev/null 2>&1 && ! command -v nix-env >/dev/null 2>&1; then
        warn "Nix not found, Cardinal cannot be installed (nix backend required)"
        note "install Nix first, then run:"
        note "  nexa repo add $CARDINAL_REPO_ID $CARDINAL_REPO_URL --trust-on-first-use"
        note "  nexa sync $CARDINAL_REPO_ID"
        note "  nexa install cardinal"
        return 0
    fi

    echo ""
    echo "=== Setting up Cardinal ==="

    # Determine repository URL: prefer local test-repo if running from this repo,
    # otherwise use the public HTTPS repository URL.
    CARDINAL_URL="$CARDINAL_REPO_URL"
    if [ -d "$CARDINAL_TEST_REPO_DIR" ]; then
        abs_dir="$(cd "$CARDINAL_TEST_REPO_DIR" && pwd)"
        CARDINAL_URL="file://$abs_dir"
        echo "install: using local test repository: $CARDINAL_URL"
    else
        echo "install: using public repository: $CARDINAL_URL"
    fi

    # Register repository (trust on first use — test repo is unsigned)
    echo "install: registering repository '$CARDINAL_REPO_ID'"
    if ! nexa repo add "$CARDINAL_REPO_ID" "$CARDINAL_URL" --trust-on-first-use 2>/dev/null; then
        warn "could not register repository (may already be registered)"
    fi

    # Sync metadata
    echo "install: syncing repository metadata"
    if ! nexa sync "$CARDINAL_REPO_ID" 2>/dev/null; then
        warn "sync failed — you may need to run 'nexa sync $CARDINAL_REPO_ID' manually"
    fi

    # Install cardinal
    echo "install: installing cardinal"
    if ! nexa install cardinal 2>/dev/null; then
        warn "cardinal install failed — try manually: nexa install cardinal"
    else
        echo ""
        echo "=== Cardinal installed ==="
        echo "  cardinal version   # verify the binary works"
        echo "  nexa verify        # check installation integrity"
        echo "  nexa remove cardinal  # uninstall when done"
    fi
}

# ---------------------------------------------------------------------------
# Parse args
# ---------------------------------------------------------------------------

FORCED_METHOD=""

for arg in "$@"; do
    case "$arg" in
        --docker) FORCED_METHOD="docker" ;;
        --binary) FORCED_METHOD="binary" ;;
        --native) FORCED_METHOD="native" ;;
        --source) FORCED_METHOD="source" ;;
        --with-nix) INSTALL_NIX="1" ;;
        --no-nix) INSTALL_NIX="0" ;;
        --with-cardinal) INSTALL_CARDINAL="1" ;;
        --no-cardinal) INSTALL_CARDINAL="0" ;;
        --help|-h)
            cat <<EOF
Usage: install.sh [--native|--binary|--docker|--source] [--with-nix|--no-nix]
                  [--with-cardinal|--no-cardinal] [--help]

Methods:
  --native   Use your distro's package manager (apt, dnf, pacman, apk, ...)
  --binary   Download pre-built static binary from GitHub Releases
  --docker   Use Docker wrapper (ghcr.io/animesao/nexa)
  --source   Build from source with cargo

Options:
  --with-nix     Install Nix too (default: on). Required for 'nexa install <pkg>'.
  --no-nix       Skip Nix installation.
  --with-cardinal Automatically install Cardinal after nexa (default: on).
  --no-cardinal  Skip Cardinal installation.

Environment:
  NEXA_VERSION       release tag (default: latest)
  NEXA_PREFIX        install directory
  NEXA_TARGET        target triple
  NEXA_INSECURE      skip digest verification (not recommended)
  INSTALL_NIX        0 or 1 (default: 1)
  INSTALL_CARDINAL   0 or 1 (default: 1)

Examples:
  curl -fsSL ... | sh                    # everything: nexa + Nix + cardinal
  sh install.sh --no-cardinal            # nexa only
  sh install.sh --source --no-nix        # build from source, skip Nix
  NEXA_PREFIX=\$HOME/.local/bin sh install.sh
EOF
            exit 0
            ;;
        *) die "unknown argument: $arg" ;;
    esac
done

# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

echo "install: detected distro=$DISTRO target=$TARGET prefix=$PREFIX"
echo "install: Nix=$INSTALL_NIX Cardinal=$INSTALL_CARDINAL"

if [ -n "$FORCED_METHOD" ]; then
    case "$FORCED_METHOD" in
        native)   install_native || die "native installation failed" ;;
        binary)   install_binary ;;
        docker)   install_docker ;;
        source)   install_source ;;
    esac
else
    # Try methods in order
    if install_native; then
        :
    elif install_binary; then
        :
    elif command -v docker >/dev/null 2>&1; then
        warn "binary and native failed, falling back to docker"
        install_docker
    elif command -v cargo >/dev/null 2>&1; then
        warn "binary, native, and docker failed, falling back to source"
        install_source
    else
        die "no installation method succeeded. Try --native, --binary, --docker, or --source"
    fi
fi

# Ensure nexa is on PATH for the rest of this script
export PATH="$PATH:$PREFIX"

# Install Nix if requested
if [ "$INSTALL_NIX" = "1" ]; then
    install_nix
fi

# Auto-setup Cardinal
setup_cardinal

echo ""
echo "install: done."
echo ""
echo "Quick check:"
echo "  nexa platform        # what machine is this?"
echo "  nexa backend list    # available backends"
echo "  cardinal version     # if Cardinal was installed"
echo "  nexa verify          # verify installation integrity"
