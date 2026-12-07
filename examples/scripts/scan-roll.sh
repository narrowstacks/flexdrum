#!/usr/bin/env bash
# Scan a strip of 35mm negatives as separate frames and give them roll metadata.
#
#   scan-roll.sh OUT_DIR [ROLL_LABEL]
#
# Runs against the built-in simulator. For a real scanner, run with SIM= (empty) and a holder
# in the scanner; FLEXDRUM_SIM_STRIP is then ignored.
set -euo pipefail

FLEXCTL=${FLEXCTL:-flexctl}
SIM=${SIM---sim}
out=${1:?usage: scan-roll.sh OUT_DIR [ROLL_LABEL]}
label=${2:-2026-001}
export FLEXDRUM_SIM_STRIP=${FLEXDRUM_SIM_STRIP:-35mm}
frame=24x36x6

mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# 1. A coarse pass over the whole holder, to find the frames. The scanner rounds --dpi to a
#    step it can do, so a low value gives the fastest one.
$FLEXCTL scan $SIM --frame "$frame" --dpi 400 --film negative -o "$tmp/preview.fff" 2>/dev/null

# 2. detect prints one table row per frame: n left top width height picture skew confidence.
#    Keep only the rows (8 fields, the first a whole number).
$FLEXCTL detect "$tmp/preview.fff" |
  awk 'NF == 8 && $1 ~ /^[0-9]+$/ { print $1, $2 "," $3 "," $4 "," $5 }' |
  while read -r n crop; do
    f=$(printf '%s/frame-%02d.fff' "$out" "$n")
    # 3. Scan each crop at the final resolution with the Print engine.
    $FLEXCTL scan $SIM --frame "$frame" --dpi 1500 --crop "$crop" \
      --film negative --engine print -o "$f" 2>/dev/null
    # 4. Roll and frame fields. Each file gets its own roll id here; step 5 unifies them.
    $FLEXCTL roll set "$f" --label "$label" --camera "Test Camera" --format 135 \
      --stock "Portra 400" --iso 400 --shot-from 2026-05-01 --frame "$n" \
      --rating $(((n % 5) + 1)) >/dev/null 2>&1
  done

# 5. Write one roll sheet from all frames, then apply it so every scan shares one roll id.
$FLEXCTL roll sheet "$out"/frame-*.fff -o "$out/roll.json" 2>/dev/null
$FLEXCTL roll apply "$out/roll.json" "$out"/frame-*.fff >/dev/null 2>&1

echo "scanned $(ls "$out"/frame-*.fff | wc -l | tr -d ' ') frames into $out"
