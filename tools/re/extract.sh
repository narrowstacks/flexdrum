#!/usr/bin/env bash
# Unpack the legacy bundle-format FlexColor installer into ./vendor (git-ignored).
# Modern Installer.app refuses old bundle .mpkg files, but the payloads are plain gzip'd pax archives.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
MPKG="${1:-$ROOT/FlexColor 4.8.13 Installer.mpkg}"
OUT="$ROOT/vendor"
rm -rf "$OUT"; mkdir -p "$OUT"
for pkg in "$MPKG"/Contents/Packages/*.pkg; do
  name="$(basename "$pkg" .pkg)"
  mkdir -p "$OUT/$name"
  (cd "$OUT/$name" && gunzip -c "$pkg/Contents/Archive.pax.gz" | pax -r)
done
APP="$OUT/flexcolor48/FlexColor.app"
mkdir -p "$ROOT/re"
lipo -thin i386 "$APP/Contents/MacOS/FlexColor" -output "$ROOT/re/FlexColor.i386"
echo "Extracted to $OUT; i386 slice at re/FlexColor.i386"
