#!/bin/sh
# Builds universal (arm64 + x86_64) macOS binaries into dist/ and checks both slices are present.
# Usage: tools/build-universal.sh [package ...]   (default: flexctl)
set -eu
cd "$(dirname "$0")/.."
packages=${*:-flexctl}
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
targets="aarch64-apple-darwin x86_64-apple-darwin"
for t in $targets; do
    rustup target add "$t" >/dev/null 2>&1 || true
    for p in $packages; do
        cargo build --release --locked -p "$p" --target "$t"
    done
done
mkdir -p dist
for p in $packages; do
    lipo -create -output "dist/$p" \
        "target/aarch64-apple-darwin/release/$p" "target/x86_64-apple-darwin/release/$p"
    archs=$(lipo -archs "dist/$p")
    case "$archs" in
        *arm64*x86_64* | *x86_64*arm64*) echo "dist/$p: $archs" ;;
        *) echo "dist/$p is not universal: $archs" >&2; exit 1 ;;
    esac
done
