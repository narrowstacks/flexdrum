#!/usr/bin/env bash
# Headless Ghidra decompile of FlexColor 4.0.3's FlexColor.dll into re/win403/decomp/<Class>.c.
# Names come from the linker map, so run extract-win403.sh first.
# Requires: brew install ghidra. RE_ROOT is the checkout that holds vendor/ and re/.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${RE_ROOT:-$(cd "$HERE/../.." && pwd)}"
RE="$ROOT/re/win403"
SCANNER='C(Scanner|HWInterface|SCSI|ModePage|Log|ReadBuffer|Protocol|FlashSize|ScanSpec).*'
mkdir -p "$RE/ghproj" "$RE/decomp"
# The scanner classes go first, because the whole program takes much longer.
"$(brew --prefix ghidra)/libexec/support/analyzeHeadless" "$RE/ghproj" FlexColor403 \
  -import "$ROOT/vendor/win403/Program_Executable_Files/DLLS/FlexColor.dll" -overwrite \
  -scriptPath "$HERE" \
  -preScript ApplyMap.java "$RE/FlexColor.map" \
  -postScript FixRegisterArgs.java "$SCANNER" \
  -postScript DumpAll.java "$RE/decomp" "$SCANNER" \
  -postScript DumpAll.java "$RE/decomp"
