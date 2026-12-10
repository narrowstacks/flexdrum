#!/bin/sh
# Prints the CHANGELOG.md section for a version: tools/release/notes.sh 0.1.0
# (the lines under "## [0.1.0]" up to the next "## ", without blank lines at either end).
set -eu
cd "$(dirname "$0")/../.."
awk -v v="$1" '
  /^## / { if (found) exit; if (index($0, "[" v "]") || $2 == v) { found = 1; next } }
  found && (seen || NF) { seen = 1; print }
' CHANGELOG.md | sed -e :a -e '/^\n*$/{$d;N;ba' -e '}'
