#!/bin/sh
# Builds Flexdrum.app for the host architecture (tools/dev-build.sh) and runs it from the
# bundle, so bundle features (Info.plist, icon, Quick Look, document types) work, with its log in
# this terminal.
# Usage: tools/dev-run.sh [--release] [-- app arguments]   e.g. tools/dev-run.sh -- --simulator
set -eu
cd "$(dirname "$0")/.."
build_args=
if [ "${1:-}" = --release ]; then
    build_args=--release
    shift
fi
[ "${1:-}" = -- ] && shift
# shellcheck disable=SC2086
tools/dev-build.sh $build_args
exec dist/dev/Flexdrum.app/Contents/MacOS/flexdrum "$@"
