#!/usr/bin/env sh
# Nexa installer — works on any Linux distribution.
#
# Methods (tried in order, stops at first success):
#
#   1. Native package manager (apt, dnf, pacman, apk, xbps, zypper, emerge)
#      — if a `nexa` package exists in your distro's repositories.
#   2. Pre-built binary from GitHub Releases — static musl binary, runs
#      on any glibc or musl distribution (Debian, Ubuntu, Fedora, Arch,
#      Alpine, Void, openSUSE, Gentoo, NixOS, …).
#   3. Docker wrapper — pulls ghcr.io/animesao/nexa and wraps it.
#   4. Source build — requires Rust toolchain + cargo.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh
#   NEXA_VERSION=0.1.0 NEXA_PREFIX=$HOME/.local/bin sh install.sh
#   sh install.sh --docker
#   sh install.sh --source
#   sh install.sh --with-nix        # also install Nix (needed for nexa install <pkg>)
#
# Environment overrides:
#   NEXA_VERSION   release tag (default: latest)
#   NEXA_PREFIX    install directory (default: /usr/local/bin, or ~/.local/bin)
#   NEXA_TARGET    target triple (default: detected from uname)
#   NEXA_INSECURE  set to 1 to skip digest verification (not recommended)
#   NEXA_METHOD    force one method: native|binary|docker|source

set -eu

NEXA_VERSION="${NEXA_VERSION:-latest}"
NEXA_PREFIX="${NEXA_PREFIX:-}"
NEXA_TARGET="${NEXA_TARGET:-}"
NEXA_INSECURE="${NEXA_INSECURE:-0}"
NEXA_METHOD="${NEXA_METHOD:-}"
INSTALL_NIX="${INSTALL_NIX:-0}"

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
                x86_64|amd64) echo "x86_64-unknown-linux-musl" ;;
                aarch64|arm64)  echo "aarch64-unknown-linux-musl" ;;
                riscv64)        echo "riscv64gc-unknown-linux-musl" ;;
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

    echo "install: nexa version $version for $target"

    url="https://github.com/animesao/nexa/releases/download/${version}/nexa-${version}-${target}.tar.gz"
    digest_url="${url}.sha256"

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
        (cd "$tmpdir" && sha256sum -c "nexa.tar.gz.sha256") \
            || die "digest verification failed — aborting"
    else
        warn "digest verification skipped (NEXA_INSECURE=1)"
    fi

    tar -xzf "$tmpdir/nexa.tar.gz" -C "$tmpdir"

    install -m755 "$tmpdir/nexa-${version}-${target}/nexa" "$PREFIX/nexa" \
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

    echo "install: installing Nix (required for nexa install <package>)"
    need_cmd curl

    # Use the official Nix installer (single-user, no sudo required)
    curl -L https://nixos.org/nix/install | sh -s -- --no-daemon \
        || die "Nix installation failed"

    note "Nix installed. You may need to log out and back in, or run:"
    note "  . $HOME/.nix-profile/etc/profile.d/nix.sh"
    echo "install: then re-run this installer or use 'nexa' normally"
}

# ---------------------------------------------------------------------------
# Post-install verification
# ---------------------------------------------------------------------------

verify_install() {
    if command -v nexa >/dev/null 2>&1; then
        echo ""
        echo "=== Nexus installed ==="
        nexa --version 2>/dev/null || nexa platform 2>/dev/null || true
        echo ""
        echo "Next steps:"
        echo "  nexa platform              # check your machine triple"
        echo "  nexa backend list          # see available backends"
        echo "  nexa backend doctor        # check Nix and native managers"
        if [ "$INSTALL_NIX" = "1" ] || command -v nix >/dev/null 2>&1; then
            echo "  nexa repo add cardinal-test file://\$(pwd)/contrib/nexa/test-repo --trust-on-first-use"
            echo "  nexa sync cardinal-test"
            echo "  nexa install cardinal"
            echo "  cardinal version"
        fi
    else
        warn "nexa binary not found on PATH after installation"
        note "make sure $PREFIX is on your PATH"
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
        --help|-h)
            cat <<EOF
Usage: install.sh [--native|--binary|--docker|--source] [--with-nix] [--help]

Methods:
  --native   Use your distro's package manager (apt, dnf, pacman, apk, ...)
  --binary   Download pre-built static binary from GitHub Releases
  --docker   Use Docker wrapper (ghcr.io/animesao/nexa)
  --source   Build from source with cargo
  --with-nix Also install Nix (required for 'nexa install <package>')

Environment:
  NEXA_VERSION  release tag (default: latest)
  NEXA_PREFIX   install directory
  NEXA_TARGET   target triple
  NEXA_INSECURE skip digest verification (not recommended)

Examples:
  curl -fsSL ... | sh                    # auto-detect best method
  sh install.sh --with-nix               # install nexa + Nix for package installs
  sh install.sh --source                 # build from source
  NEXA_PREFIX=$HOME/.local/bin sh install.sh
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

if [ "$INSTALL_NIX" = "1" ]; then
    install_nix
fi

verify_install

echo ""
echo "install: done."
