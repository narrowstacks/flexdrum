#!/usr/bin/env bash
# Headless Ghidra decompile of the i386 slice into re/decomp/<Class>.c (one file per C++ class).
# Requires: brew install ghidra. Takes ~30-60 min on an M-series Mac.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
mkdir -p "$ROOT/re/ghproj" "$ROOT/re/decomp"
"$(brew --prefix ghidra)/libexec/support/analyzeHeadless" "$ROOT/re/ghproj" FlexColor \
  -import "$ROOT/re/FlexColor.i386" -overwrite \
  -scriptPath "$ROOT/tools/re" -postScript DumpAll.java "$ROOT/re/decomp"
