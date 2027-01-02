#!/bin/sh
# Builds universal (arm64 + x86_64) macOS binaries into dist/ and checks both slices are present.
# flexctl and flexdrum-host x86_64 target macOS 10.13 (checked with tools/check-macos-min.sh); the
# rest targets 11.0.
# Usage: tools/build-universal.sh [package ...]   (default: flexctl flexdrum-host flexdrum)
# When flexdrum is built it is also wrapped in dist/Flexdrum.app, with flexdrum-host inside.
# The binaries are stripped; their function names go to dist/symbols/<rust target>/<package>.dSYM.
#
# The release builds the two architectures on separate runners and merges them on a third:
#   UNIVERSAL_ONLY_TARGET=<rust target>  build just that target and copy its binaries to
#                                        dist/slices/<target>/<package>, then stop
#   UNIVERSAL_SLICES=<dir>               build nothing; merge the binaries in <dir>/<target>/<package>
set -eu
cd "$(dirname "$0")/.."
packages=${*:-flexctl flexdrum-host flexdrum}
# Each program gets a .dSYM with its function names (see "symbols" below).
export CARGO_PROFILE_DIST_SPLIT_DEBUGINFO=packed
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
# The scanner hosts (flexctl and flexdrum-host) also run on Intel Macs back to High Sierra, so their
# x86_64 slices target 10.13. arm64 starts at 11.0, and the app needs 11.0 (Metal, GPUI).
FLEXCTL_X86_TARGET="${FLEXCTL_X86_TARGET:-10.13}"
targets=${UNIVERSAL_ONLY_TARGET:-aarch64-apple-darwin x86_64-apple-darwin}
[ -n "${UNIVERSAL_SLICES:-}" ] && targets=
runs_on_old_macs() { [ "$1" = flexctl ] || [ "$1" = flexdrum-host ]; }
for t in $targets; do
    rustup target add "$t" >/dev/null 2>&1 || true
    for p in $packages; do
        if runs_on_old_macs "$p" && [ "$t" = x86_64-apple-darwin ]; then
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
    elif runs_on_old_macs "$1" && [ "$2" = x86_64-apple-darwin ]; then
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
        rm -rf "dist/slices/$UNIVERSAL_ONLY_TARGET/$p.dSYM"
        cp -RL "$(slice_path "$p" "$UNIVERSAL_ONLY_TARGET").dSYM" "dist/slices/$UNIVERSAL_ONLY_TARGET/$p.dSYM"
        echo "dist/slices/$UNIVERSAL_ONLY_TARGET/$p"
    done
    exit 0
fi
export SYMBOLS_DIR="$PWD/dist/symbols"
rm -rf "$SYMBOLS_DIR"
for p in $packages; do
    lipo -create -output "dist/$p" \
        "$(slice_path "$p" aarch64-apple-darwin)" "$(slice_path "$p" x86_64-apple-darwin)"
    chmod +x "dist/$p" # slices from workflow artifacts lose their mode
    for t in aarch64-apple-darwin x86_64-apple-darwin; do
        mkdir -p "$SYMBOLS_DIR/$t"
        cp -RL "$(slice_path "$p" "$t").dSYM" "$SYMBOLS_DIR/$t/$p.dSYM"
    done
    tools/release/strip-macos.sh "dist/$p" "$SYMBOLS_DIR"/*/"$p.dSYM"
    archs=$(lipo -archs "dist/$p")
    case "$archs" in
        *arm64*x86_64* | *x86_64*arm64*) echo "dist/$p: $archs" ;;
        *) echo "dist/$p is not universal: $archs" >&2; exit 1 ;;
    esac
    if runs_on_old_macs "$p"; then
        tools/check-macos-min.sh "dist/$p" x86_64 "$FLEXCTL_X86_TARGET"
        tools/check-macos-min.sh "dist/$p" arm64 11.0
    fi
done

case " $packages " in
    *" flexdrum "*)
        tools/make-app.sh dist/Flexdrum.app dist/flexdrum
        case " $packages " in
            *" flexdrum-host "*) tools/add-host-app.sh dist/Flexdrum.app dist/flexdrum-host ;;
        esac
        ;;
esac
