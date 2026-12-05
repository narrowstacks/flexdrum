#!/usr/bin/env bash
# Build FlexColor Modern as a universal (arm64 + x86_64) .app, plus the flexctl CLI.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
swift build -c release --arch arm64 --arch x86_64
BIN="$ROOT/.build/out/Products/Release"
[ -d "$BIN" ] || BIN="$ROOT/.build/apple/Products/Release"
OUT="$ROOT/dist"
APP="$OUT/FlexColor Modern.app"
rm -rf "$OUT"; mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN/FlexColorApp" "$APP/Contents/MacOS/"
cp "$ROOT/Resources/Info.plist" "$APP/Contents/"
cp "$BIN/flexctl" "$OUT/"
for f in "$APP/Contents/MacOS/FlexColorApp" "$OUT/flexctl"; do
  archs="$(lipo -archs "$f")"
  [[ "$archs" == *arm64* && "$archs" == *x86_64* ]] || { echo "NOT UNIVERSAL: $f ($archs)"; exit 1; }
  echo "$(basename "$f"): $archs"
done
codesign --force --deep --sign - "$APP"
codesign --force --sign - "$OUT/flexctl"
echo "Built $APP"
