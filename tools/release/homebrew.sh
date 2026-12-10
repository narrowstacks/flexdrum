#!/bin/sh
# Writes the Homebrew casks for a published release into <out>/Casks, from the templates in
# packaging/homebrew/ and the release's SHA256SUMS. The homebrew workflow pushes them to the tap,
# narrowstacks/homebrew-flexdrum. See docs/releasing.md.
#
#   tools/release/homebrew.sh 0.2.0 dist/SHA256SUMS tap
set -eu
version=$1 sums=$2 out=$3
root=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$out/Casks"
cask() { # name file
    sha=$(awk -v f="$2" '$2 == f || $2 == "*" f { print $1 }' "$sums")
    if [ -z "$sha" ]; then
        echo "$sums has no $2" >&2
        exit 1
    fi
    # Without the template's own header comment (the casks have no other top-level comments).
    sed -e '/^# /d' -e "s/@VERSION@/$version/" -e "s/@SHA256@/$sha/" \
        "$root/packaging/homebrew/$1.rb" > "$out/Casks/$1.rb"
    echo "$out/Casks/$1.rb"
}
cask flexdrum "Flexdrum-$version-macos.dmg"
cask flexctl "flexctl-$version-macos.zip"
