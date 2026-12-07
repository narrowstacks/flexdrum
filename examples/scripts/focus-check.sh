#!/usr/bin/env bash
# Check scans for a soft side of the frame. Exits 1 when any scan gets a focus warning.
#
#   focus-check.sh SCAN...
#
# flexctl focus always exits 0; a finding is a line starting with "warning:" on stdout.
set -uo pipefail

FLEXCTL=${FLEXCTL:-flexctl}
bad=0
for f in "$@"; do
  warning=$($FLEXCTL focus "$f" 2>&1 | grep '^warning:' || true)
  if [[ -n $warning ]]; then
    echo "$f: ${warning#warning: }"
    bad=$((bad + 1))
  else
    echo "$f: ok"
  fi
done
[[ $bad -eq 0 ]]
