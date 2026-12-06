#!/bin/sh
# Runs UI scripts against the real app window offscreen (no display needed, works with the screen
# asleep or locked). Scans and holder profiles go to temp folders, never the user's.
#
#   tools/ui-test.sh                 run every tests/ui/*.txt, report pass/fail
#   tools/ui-test.sh SCRIPT [ARGS]   run one script (ARGS: --size WxH)
#
# A script's "# env: NAME=value" lines set environment variables for it.
# Commands: see crates/flexdrum/src/bin/flexdrum-uitest.rs.
set -eu
cd "$(dirname "$0")/.."
cargo build -q -p flexdrum --features "ui-test ${UITEST_FEATURES:-}" --bin flexdrum-uitest
bin=${CARGO_TARGET_DIR:-target}/debug/flexdrum-uitest

run() {
    vars=$(sed -n 's/^# env: *//p' "$1")
    env $vars "$bin" "$@"
}

if [ $# -gt 0 ]; then
    run "$@"
    exit
fi
failed=0
for t in tests/ui/*.txt; do
    if out=$(run "$t" 2>&1); then
        echo "ok    $t"
    else
        echo "FAIL  $t"
        # The failing line first: the state dump after it can push it out of the tail.
        echo "$out" | grep '^line [0-9]*:' | sed 's/^/      /'
        echo "$out" | tail -20 | sed 's/^/      /'
        failed=1
    fi
done
exit $failed
