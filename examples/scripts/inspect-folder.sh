#!/usr/bin/env bash
# One line per 3F file under a folder: size, resolution, film setting, roll and frame.
#
#   inspect-folder.sh DIR
set -euo pipefail

FLEXCTL=${FLEXCTL:-flexctl}
dir=${1:?usage: inspect-folder.sh DIR}

printf '%-28s %-12s %5s  %-14s %s\n' file pixels dpi film roll
find "$dir" -type f -name '*.fff' | sort | while read -r f; do
  # inspect prints "image W x H px, N dpi", a "*" line for the current setting
  # ("film Positive,") and, when the scan has one, a "roll" line.
  $FLEXCTL inspect "$f" 2>/dev/null | awk -v name="$(basename "$f")" '
    $1 == "image" { px = $2 "x" $4; dpi = $6 }
    $1 == "*"     { match($0, /film [A-Za-z]+/); film = substr($0, RSTART + 5, RLENGTH - 5) }
    $1 == "roll"  { roll = $2 " " $3 " " $4 " " $5 " " $6 }
    END { printf "%-28s %-12s %5s  %-14s %s\n", name, px, dpi, film, roll }'
done
