#!/bin/sh
# Runs UI scripts against the real app window offscreen (no display needed, works with the screen
# asleep or locked). Scans and holder profiles go to temp folders, never the user's.
#
#   tools/ui-test.sh                 run every tests/ui/*.txt, report pass/fail
#   tools/ui-test.sh SCRIPT [ARGS]   run one script (ARGS: --size WxH)
#
# A script's "# env: NAME=value" lines set environment variables for it.
# A script that scans to check the flow, not the pixels, picks 1600 dpi before the scan
# (click-id res-dropdown, click-id res-1600): native frames take minutes to develop and save.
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
# Scripts run in parallel (each gets its own temp output and config folders), longest first.
# UI_TEST_JOBS sets how many at once (default 4: more contend for the GPU and run slower).
jobs=${UI_TEST_JOBS:-4}
logs=$(mktemp -d)
trap 'rm -rf "$logs"' EXIT
export bin logs
# Rough longest-first order keeps the slow scripts from starting last.
ls -S tests/ui/*.txt | xargs -P "$jobs" -n 1 sh -c '
    t=$1
    log="$logs/$(basename "$t").log"
    vars=$(sed -n "s/^# env: *//p" "$t")
    start=$(date +%s)
    if env $vars "$bin" "$t" >"$log" 2>&1; then r=ok; else r=FAIL; fi
    echo "$r $(( $(date +%s) - start ))" >"$log.result"
' _
failed=0
for t in tests/ui/*.txt; do
    log="$logs/$(basename "$t").log"
    read -r r secs <"$log.result"
    if [ "$r" = ok ]; then
        printf 'ok    %-40s %4ss\n' "$t" "$secs"
    else
        printf 'FAIL  %-40s %4ss\n' "$t" "$secs"
        # The failing line first: the state dump after it can push it out of the tail.
        grep '^line [0-9]*:' "$log" | sed 's/^/      /'
        tail -20 "$log" | sed 's/^/      /'
        failed=1
    fi
done
exit $failed
