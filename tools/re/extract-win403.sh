#!/usr/bin/env bash
# Unpack the FlexColor 4.0.3 Windows installer (InstallShield) into vendor/win403, and the linker
# map that Imacon shipped with it into re/win403. Both folders are git-ignored.
# Requires: brew install unshield. RE_ROOT puts the output somewhere other than this checkout.
set -euo pipefail
ROOT="${RE_ROOT:-$(cd "$(dirname "$0")/../.." && pwd)}"
SRC="${1:-$ROOT/FlexColor 4.0.3 (Windows)}"
OUT="$ROOT/vendor/win403"
rm -rf "$OUT"; mkdir -p "$OUT" "$ROOT/re/win403"
unshield -d "$OUT" x "$SRC/data1.cab" >/dev/null
unzip -o -q "$OUT/Program_Executable_Files/Misc/FlexColorMap.zip" -d "$ROOT/re/win403"
echo "Extracted to $OUT; linker map at $ROOT/re/win403/FlexColor.map"
