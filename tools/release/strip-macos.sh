#!/bin/sh
# Strips a macOS binary, after checking that the .dSYM files have the function names of this exact
# build (the same UUIDs). One .dSYM per architecture, or one for all.
# Usage: tools/release/strip-macos.sh <binary> <file.dSYM ...>
set -eu
bin=${1:?usage: tools/release/strip-macos.sh <binary> <file.dSYM ...>}
shift
uuids() { for f in "$@"; do dwarfdump --uuid "$f"; done | awk '{ print $2 }' | sort; }
strip "$bin"
want=$(uuids "$bin") have=$(uuids "$@")
if [ -z "$want" ] || [ "$want" != "$have" ]; then
    echo "error: the symbols do not match $bin" >&2
    printf 'binary:\n%s\nsymbols:\n%s\n' "$want" "$have" >&2
    exit 1
fi
for f in "$@"; do
    if ! nm "$f"/Contents/Resources/DWARF/* | grep -q flexdrum; then
        echo "error: $f has no function names" >&2
        exit 1
    fi
done
echo "$bin: stripped, symbols match"
