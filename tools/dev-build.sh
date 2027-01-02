#!/bin/sh
# Builds Flexdrum.app for the host architecture only (no universal binary), for local testing:
# dist/dev/Flexdrum.app with the same Info.plist, icon and Quick Look extensions as a release,
# signed ad hoc. Faster than tools/build-universal.sh: one architecture, and the dev profile by
# default. tools/dev-run.sh builds and runs it.
# Usage: tools/dev-build.sh [--release]
set -eu
cd "$(dirname "$0")/.."
profile=debug
flag=
case "${1:-}" in
    --release) profile=release flag=--release ;;
    "") ;;
    *) echo "usage: tools/dev-build.sh [--release]" >&2; exit 2 ;;
esac
host=$(rustc -vV | sed -n 's/^host: //p')
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
# shellcheck disable=SC2086
cargo build $flag -p flexdrum -p flexdrum-host
tools/make-app.sh dist/dev/Flexdrum.app "${CARGO_TARGET_DIR:-target}/$profile/flexdrum" "$host"
tools/add-host-app.sh dist/dev/Flexdrum.app "${CARGO_TARGET_DIR:-target}/$profile/flexdrum-host"
