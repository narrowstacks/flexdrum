#!/bin/sh
# Builds universal (arm64 + x86_64) macOS binaries into dist/ and checks both slices are present.
# flexctl x86_64 targets macOS 10.13 (checked with tools/check-macos-min.sh); the rest targets 11.0.
# Usage: tools/build-universal.sh [package ...]   (default: flexctl flexdrum)
# When flexdrum is built it is also wrapped in dist/Flexdrum.app.
#
# The release builds the two architectures on separate runners and merges them on a third:
#   UNIVERSAL_ONLY_TARGET=<rust target>  build just that target and copy its binaries to
#                                        dist/slices/<target>/<package>, then stop
#   UNIVERSAL_SLICES=<dir>               build nothing; merge the binaries in <dir>/<target>/<package>
set -eu
cd "$(dirname "$0")/.."
packages=${*:-flexctl flexdrum}
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
# flexctl (notably `flexctl serve`) also runs on Intel Macs back to High Sierra, so its x86_64
# slice targets 10.13. arm64 starts at 11.0, and the app needs 11.0 (Metal, GPUI).
FLEXCTL_X86_TARGET="${FLEXCTL_X86_TARGET:-10.13}"
targets=${UNIVERSAL_ONLY_TARGET:-aarch64-apple-darwin x86_64-apple-darwin}
[ -n "${UNIVERSAL_SLICES:-}" ] && targets=
for t in $targets; do
    rustup target add "$t" >/dev/null 2>&1 || true
    for p in $packages; do
        if [ "$p" = flexctl ] && [ "$t" = x86_64-apple-darwin ]; then
            # Own target dir: cargo does not track the deployment target for pure Rust crates,
            # so sharing one with the 11.0 builds could reuse objects built for 11.0. The cc
            # crate for the C shim reads MACOSX_DEPLOYMENT_TARGET too.
            MACOSX_DEPLOYMENT_TARGET="$FLEXCTL_X86_TARGET" cargo build --profile dist --locked -p "$p" \
                --target "$t" --target-dir "${CARGO_TARGET_DIR:-target}/min-$FLEXCTL_X86_TARGET"
        else
            cargo build --profile dist --locked -p "$p" --target "$t"
        fi
    done
done
slice_path() { # package target
    if [ -n "${UNIVERSAL_SLICES:-}" ]; then
        echo "$UNIVERSAL_SLICES/$2/$1"
    elif [ "$1" = flexctl ] && [ "$2" = x86_64-apple-darwin ]; then
        echo "${CARGO_TARGET_DIR:-target}/min-$FLEXCTL_X86_TARGET/$2/dist/$1"
    else
        echo "${CARGO_TARGET_DIR:-target}/$2/dist/$1"
    fi
}
mkdir -p dist
if [ -n "${UNIVERSAL_ONLY_TARGET:-}" ]; then
    for p in $packages; do
        mkdir -p "dist/slices/$UNIVERSAL_ONLY_TARGET"
        cp "$(slice_path "$p" "$UNIVERSAL_ONLY_TARGET")" "dist/slices/$UNIVERSAL_ONLY_TARGET/$p"
        echo "dist/slices/$UNIVERSAL_ONLY_TARGET/$p"
    done
    exit 0
fi
for p in $packages; do
    lipo -create -output "dist/$p" \
        "$(slice_path "$p" aarch64-apple-darwin)" "$(slice_path "$p" x86_64-apple-darwin)"
    chmod +x "dist/$p" # slices from workflow artifacts lose their mode
    archs=$(lipo -archs "dist/$p")
    case "$archs" in
        *arm64*x86_64* | *x86_64*arm64*) echo "dist/$p: $archs" ;;
        *) echo "dist/$p is not universal: $archs" >&2; exit 1 ;;
    esac
    if [ "$p" = flexctl ]; then
        tools/check-macos-min.sh "dist/$p" x86_64 "$FLEXCTL_X86_TARGET"
        tools/check-macos-min.sh "dist/$p" arm64 11.0
    fi
done

case " $packages " in
    *" flexdrum "*)
        tools/make-app.sh dist/Flexdrum.app dist/flexdrum
        ;;
esac
