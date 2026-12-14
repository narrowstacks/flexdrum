#!/bin/sh
# Checks that the committed icon files were rendered from the committed sources: compares the
# checksums of both with packaging/icons/checksums.sha256, which tools/make-icons.sh writes.
# actool output differs on every run, so the check cannot rebuild Assets.car and compare it; this
# catches an edit to flexdrum.svg or flexdrum.icon without a new tools/make-icons.sh run.
# --write rewrites the list (tools/make-icons.sh does this).
set -eu
cd "$(dirname "$0")/../packaging/icons"
if command -v sha256sum >/dev/null; then sum() { sha256sum "$@"; }; else sum() { shasum -a 256 "$@"; }; fi
list() {
    find flexdrum.svg flexdrum.icon flexdrum.icns flexdrum.ico flexdrum.png Assets.car -type f \
        ! -name .DS_Store | LC_ALL=C sort | while read -r f; do sum "$f"; done
}
if [ "${1:-}" = --write ]; then
    list > checksums.sha256
    exit
fi
if ! list | diff -u checksums.sha256 -; then
    echo "The icon files do not match their sources: run tools/make-icons.sh (needs Xcode 26 or" >&2
    echo "later) and commit packaging/icons." >&2
    exit 1
fi
echo "Icon files match their sources."
