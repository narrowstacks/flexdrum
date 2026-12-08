#!/bin/sh
# Fails if a Mach-O slice declares a minimum macOS newer than the limit.
# Usage: tools/check-macos-min.sh <binary> <arch> <max-version>   e.g. dist/flexctl x86_64 10.13
set -eu
bin=$1 arch=$2 max=$3
slice=$(mktemp)
trap 'rm -f "$slice"' EXIT
if [ "$(lipo -archs "$bin")" = "$arch" ]; then
    cp "$bin" "$slice"
else
    lipo "$bin" -thin "$arch" -output "$slice"
fi
# LC_BUILD_VERSION prints "minos X"; the older LC_VERSION_MIN_MACOSX prints "version X".
min=$(otool -l "$slice" | awk '
    /cmd LC_BUILD_VERSION/ { want = "minos"; next }
    /cmd LC_VERSION_MIN_MACOSX/ { want = "version"; next }
    want && $1 == want { print $2; exit }')
if [ -z "$min" ]; then
    echo "$bin ($arch): no minimum macOS version found" >&2
    exit 1
fi
# Compare as major*10000+minor*100+patch.
num() { echo "$1" | awk -F. '{ printf "%d", $1 * 10000 + $2 * 100 + $3 }'; }
if [ "$(num "$min")" -gt "$(num "$max")" ]; then
    echo "$bin ($arch): minos $min is newer than $max" >&2
    exit 1
fi
echo "$bin ($arch): minos $min (limit $max)"
