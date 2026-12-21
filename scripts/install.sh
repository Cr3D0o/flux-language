#!/bin/sh
# Build and install the FLUX compiler (fluxc).
# Usage: ./scripts/install.sh [--prefix DIR]
# Default prefix: $PREFIX or $HOME/.local (binary goes to <prefix>/bin/fluxc).
set -eu

PREFIX="${PREFIX:-$HOME/.local}"
if [ "${1:-}" = "--prefix" ]; then
    if [ -z "${2:-}" ]; then
        echo "error: --prefix requires a directory" >&2
        exit 2
    fi
    PREFIX="$2"
fi

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)

command -v cargo >/dev/null 2>&1 || {
    echo "error: cargo (Rust toolchain) is required: https://rustup.rs" >&2
    exit 1
}
command -v clang >/dev/null 2>&1 || {
    echo "error: clang is required to compile generated LLVM IR and the C runtime" >&2
    exit 1
}
command -v ar >/dev/null 2>&1 || {
    echo "error: ar is required to build the FLUX runtime archive" >&2
    exit 1
}

echo "building fluxc (release)..."
cargo build --release --locked --manifest-path "$ROOT/Cargo.toml"

mkdir -p "$PREFIX/bin"
install -m 0755 "$ROOT/target/release/fluxc" "$PREFIX/bin/fluxc"
echo "installed $PREFIX/bin/fluxc"

case ":${PATH}:" in
    *":$PREFIX/bin:"*) ;;
    *)
        echo "Add $PREFIX/bin to your PATH to run fluxc from any directory:"
        echo "  export PATH=\"$PREFIX/bin:\$PATH\""
        ;;
esac

"$PREFIX/bin/fluxc" version
