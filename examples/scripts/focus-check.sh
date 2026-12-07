#!/usr/bin/env bash
# Check scans for a soft side of the frame. Exits 1 when any scan gets a focus warning or fails.
#
#   focus-check.sh SCAN...
#
# Needs jq. `focus --fail-on-warning` exits 3 on a warning; --json carries the message.
set -uo pipefail

FLEXCTL=${FLEXCTL:-flexctl}
bad=0
for f in "$@"; do
  json=$($FLEXCTL focus "$f" --json --fail-on-warning 2>/dev/null)
  case $? in
    0) echo "$f: ok" ;;
    3)
      echo "$f: $(jq -r '"\(.warning.message) (ratio \(.warning.ratio * 100 | round / 100))"' <<<"$json")"
      bad=$((bad + 1))
      ;;
    *)
      echo "$f: could not be checked" >&2
      bad=$((bad + 1))
      ;;
  esac
done
[[ $bad -eq 0 ]]
