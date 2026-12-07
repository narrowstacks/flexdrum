#!/usr/bin/env bash
# One line per 3F file under a folder: size, resolution, film setting, roll and frame.
#
#   inspect-folder.sh DIR
#
# Needs jq. `inspect --json` has the fields; see the JSON output section of docs/cli.md.
set -euo pipefail

FLEXCTL=${FLEXCTL:-flexctl}
dir=${1:?usage: inspect-folder.sh DIR}

printf '%-28s %-12s %5s  %-14s %s\n' file pixels dpi film roll
find "$dir" -type f -name '*.fff' | sort | while read -r f; do
  $FLEXCTL inspect "$f" --json 2>/dev/null | jq -r --arg name "$(basename "$f")" '
    [$name, "\(.width)x\(.height)", (.dpi | round | tostring),
     (.settings[] | select(.current) | .film),
     (if .roll then "roll \(.roll.label) (\(.roll.id)), frame \(.frame.frame_no // "-")" else "" end)]
    | @tsv' |
    while IFS=$'\t' read -r name px dpi film roll; do
      printf '%-28s %-12s %5s  %-14s %s\n' "$name" "$px" "$dpi" "$film" "$roll"
    done
done
