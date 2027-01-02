#!/bin/sh
# Builds one architecture of the macOS release (flexctl, flexdrum-host and flexdrum) into
# dist/slices/<target>/, for tools/release/macos.sh to merge with UNIVERSAL_SLICES. The release
# runs one per architecture on separate runners. Sourcing common.sh exports the update feed and
# key, which are compiled in, so the slices match a local tools/release/macos.sh build.
# Usage: tools/release/macos-slice.sh aarch64-apple-darwin|x86_64-apple-darwin
set -eu
target=${1:?usage: tools/release/macos-slice.sh <rust target>}
. "$(dirname "$0")/common.sh"
UNIVERSAL_ONLY_TARGET=$target tools/build-universal.sh flexctl flexdrum-host flexdrum
