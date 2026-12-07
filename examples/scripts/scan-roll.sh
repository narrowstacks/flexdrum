#!/usr/bin/env bash
# Scan a strip of 35mm negatives as separate frames and give them roll metadata.
#
#   scan-roll.sh OUT_DIR [ROLL_LABEL]
#
# Runs against the built-in simulator. For a real scanner, run with SIM= (empty) and a holder
# in the scanner; FLEXDRUM_SIM_STRIP is then ignored. Needs jq.
set -euo pipefail

FLEXCTL=${FLEXCTL:-flexctl}
SIM=${SIM---sim}
out=${1:?usage: scan-roll.sh OUT_DIR [ROLL_LABEL]}
label=${2:-2026-001}
export FLEXDRUM_SIM_STRIP=${FLEXDRUM_SIM_STRIP:-35mm}
frame=24x36x6
# One id for the whole roll: every `roll set --roll-id` with it joins the same roll.
roll_id=R-$(printf %s "$label" | tr -c 'A-Za-z0-9\n' '-')

mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# 1. A coarse pass over the whole holder, to find the frames. The scanner rounds --dpi to a
#    step it can do, so a low value gives the fastest one.
$FLEXCTL scan $SIM --frame "$frame" --dpi 400 --film negative -o "$tmp/preview.fff" 2>/dev/null

# 2. detect --json lists the frames with their crops (cm from the top-left, as --crop wants).
#    Blank frames (no picture) are skipped.
$FLEXCTL detect "$tmp/preview.fff" --json |
  jq -r '.frames[] | select(.blank | not) | "\(.index) \(.left),\(.top),\(.width),\(.height)"' |
  while read -r n crop; do
    f=$(printf '%s/frame-%02d.fff' "$out" "$n")
    # 3. Scan each crop at the final resolution with the Print engine.
    $FLEXCTL scan $SIM --frame "$frame" --dpi 1500 --crop "$crop" \
      --film negative --engine print -o "$f" 2>/dev/null
    # 4. Roll and frame fields. The shared --roll-id puts every frame on one roll.
    $FLEXCTL roll set "$f" --roll-id "$roll_id" --label "$label" --camera "Test Camera" --format 135 \
      --stock "Portra 400" --iso 400 --shot-from 2026-05-01 --frame "$n" \
      --rating $(((n % 5) + 1)) >/dev/null 2>&1
  done

# 5. Write one roll sheet from all frames (a record of the roll, and input for other tools).
$FLEXCTL roll sheet "$out"/frame-*.fff -o "$out/roll.json" 2>/dev/null

echo "scanned $(ls "$out"/frame-*.fff | wc -l | tr -d ' ') frames into $out"
