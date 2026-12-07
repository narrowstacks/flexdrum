#!/usr/bin/env bash
# Exposure summary of a roll from its scans, using the JSON report and jq.
#
#   roll-exposure.sh SCAN...
set -euo pipefail

FLEXCTL=${FLEXCTL:-flexctl}
report=$($FLEXCTL roll report "$@" --json 2>/dev/null)

echo "verdict: $(jq -r '.exposure.kind' <<<"$report")"
echo "pushed:  $(jq -r '.pushed' <<<"$report")"
jq -r '.warnings[]? | "warning: \(.)"' <<<"$report"

# Frame table: label, shadow, mid, highlight density, tab separated.
printf 'frame\tshadow\tmid\thighlight\n'
jq -r '.frames[] | [.label, .shadow, .mid, .highlight] | @tsv' <<<"$report"

# The thinnest and densest frames by mid-tone density.
echo "thinnest: $(jq -r '[.frames[]] | min_by(.mid) | .label' <<<"$report")"
echo "densest:  $(jq -r '[.frames[]] | max_by(.mid) | .label' <<<"$report")"
