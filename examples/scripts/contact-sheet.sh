#!/usr/bin/env bash
# Import a roll into a temporary library and write its contact sheet as a PDF and JPEG pages.
#
#   contact-sheet.sh SCAN_DIR ROLL_LABEL OUT_DIR
set -euo pipefail

FLEXCTL=${FLEXCTL:-flexctl}
dir=${1:?usage: contact-sheet.sh SCAN_DIR ROLL_LABEL OUT_DIR}
roll=${2:?roll label}
out=${3:?output folder}
FLEXDRUM_CONFIG_DIR=$(mktemp -d)
export FLEXDRUM_CONFIG_DIR
trap 'rm -rf "$FLEXDRUM_CONFIG_DIR"' EXIT
mkdir -p "$out"

$FLEXCTL library import "$dir" >/dev/null 2>&1

# A4 PDF, 6 x 6 grid of 3:2 frames for 35mm.
$FLEXCTL contact-sheet --roll "$roll" --layout 35mm -o "$out/$roll.pdf" 2>&1 | tail -1

# JPEG pages for sharing, smaller, only the frame numbers.
$FLEXCTL contact-sheet --roll "$roll" --layout 35mm --ppi 150 --no-captions \
  -o "$out/$roll.jpg" 2>&1 | tail -1
