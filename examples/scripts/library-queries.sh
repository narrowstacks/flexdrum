#!/usr/bin/env bash
# Import a folder of scans into a library and query it.
#
#   library-queries.sh SCAN_DIR
#
# Uses a throwaway library in a temporary config folder, so your real library is untouched.
# Drop the FLEXDRUM_CONFIG_DIR line to use the app's library.
set -euo pipefail

FLEXCTL=${FLEXCTL:-flexctl}
dir=${1:?usage: library-queries.sh SCAN_DIR}
FLEXDRUM_CONFIG_DIR=$(mktemp -d)
export FLEXDRUM_CONFIG_DIR
trap 'rm -rf "$FLEXDRUM_CONFIG_DIR"' EXIT

$FLEXCTL library import "$dir" 2>&1 | tail -1

echo "--- rolls"
$FLEXCTL library list --rolls 2>/dev/null

echo "--- four stars or better (id, title, stock, film, stars, path)"
$FLEXCTL library list --rating 4 2>/dev/null

echo "--- search by word"
$FLEXCTL library list -s portra 2>/dev/null | wc -l | xargs echo "matches:"

echo "--- paths of the scans shot in May 2026"
$FLEXCTL library list --from 2026-05-01 --to 2026-05-31 2>/dev/null | cut -f6

echo "--- check the files for silent changes (exit 2 means a problem)"
$FLEXCTL library verify --all 2>&1 | tail -2
