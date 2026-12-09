#!/usr/bin/env sh
# Nexa installer
#
# Two ways to install Nexa:
#
#   1. Binary (default): download a release tarball from GitHub Releases,
#      verify its SHA-256 digest, and install the `nexa` binary into PATH.
#   2. Docker (--docker): pull the published image from GitHub Packages
#      (ghcr.io/animesao/nexa) and create a wrapper script on PATH.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh
#   NEXA_VERSION=0.1.0 curl -fsSL ... | sh
#   NEXA_PREFIX=$HOME/.local/bin curl -fsSL ... | sh
#   sh install.sh --docker
#
# Environment overrides:
#   NEXA_VERSION   release tag (default: latest)
#   NEXA_PREFIX    install directory (default: /usr/local/bin, or ~/.local/bin)
#   NEXA_TARGET    target triple (default: detected from uname)
#   NEXA_INSECURE  set to 1 to skip digest verification (not recommended)

set -eu

USE_DOCKER="${NEXA_USE_DOCKER:-0}"
NEXA_VERSION="${NEXA_VERSION:-latest}"
NEXA_PREFIX="${NEXA_PREFIX:-}"
NEXA_TARGET="${NEXA_TARGET:-}"
NEXA_INSECURE="${NEXA_INSECURE:-0}"

die() {
    echo "install: error: $*" >&2
    exit 1
}

need_cmd() {
    if ! command -v "$1" >/dev/null 2>&1; then
        die "required command not found: $1"
    fi
}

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
                aarch64|arm64)  echo "aarch64-unknown-linux-musl" ;;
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
    target="$(detect_target)"

    echo "install: nexa version $version for $target"

    url="https://github.com/animesao/nexa/releases/download/${version}/nexa-${version}-${target}.tar.gz"
    digest_url="${url}.sha256"

    if [ -z "$NEXA_PREFIX" ]; then
        if [ -w /usr/local/bin ] 2>/dev/null || [ "$(id -u)" = "0" ]; then
            NEXA_PREFIX="/usr/local/bin"
        else
            NEXA_PREFIX="$HOME/.local/bin"
        fi
    fi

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
        echo "install: warning — digest verification skipped (NEXA_INSECURE=1)"
    fi

    tar -xzf "$tmpdir/nexa.tar.gz" -C "$tmpdir"

    mkdir -p "$NEXA_PREFIX"
    install -m755 "$tmpdir/nexa-${version}-${target}/nexa" "$NEXA_PREFIX/nexa" \
        || die "could not install to $NEXA_PREFIX"

    echo "install: nexa installed to $NEXA_PREFIX/nexa"

    if ! command -v nexa >/dev/null 2>&1; then
        echo "install: note: $NEXA_PREFIX may not be on your PATH"
        echo "install: add this to your shell profile:"
        echo "install:   export PATH=\"\$PATH:$NEXA_PREFIX\""
    fi

    echo "install: run 'nexa --version' to verify"
}

install_docker() {
    need_cmd docker

    image="ghcr.io/animesao/nexa:latest"
    if [ "$NEXA_VERSION" != "latest" ]; then
        image="ghcr.io/animesao/nexa:${NEXA_VERSION#v}"
    fi

    echo "install: pulling $image"
    docker pull "$image" || die "could not pull $image"

    # Create a wrapper on PATH so `nexa` just works.
    if [ -z "$NEXA_PREFIX" ]; then
        if [ -w /usr/local/bin ] 2>/dev/null || [ "$(id -u)" = "0" ]; then
            NEXA_PREFIX="/usr/local/bin"
        else
            NEXA_PREFIX="$HOME/.local/bin"
        fi
    fi
    mkdir -p "$NEXA_PREFIX"

    tag="latest"
    if [ "$NEXA_VERSION" != "latest" ]; then
        tag="${NEXA_VERSION#v}"
    fi

    cat > "$NEXA_PREFIX/nexa" <<EOF
#!/usr/bin/env sh
exec docker run --rm -i ghcr.io/animesao/nexa:${tag} "\$@"
EOF
    chmod +x "$NEXA_PREFIX/nexa"

    echo "install: nexa docker wrapper installed to $NEXA_PREFIX/nexa"
    echo "install: run 'nexa --version' to verify"
}

# ---------------------------------------------------------------------------
# Parse args
# ---------------------------------------------------------------------------
for arg in "$@"; do
    case "$arg" in
        --docker) USE_DOCKER=1 ;;
        --help|-h)
            echo "Usage: install.sh [--docker] [--help]"
            exit 0
            ;;
        *) die "unknown argument: $arg" ;;
    esac
done

if [ "$USE_DOCKER" = "1" ]; then
    install_docker
else
    install_binary
fi
