#!/bin/sh
# Writes the Homebrew casks for a published release into <out>/Casks, from the templates in
# packaging/homebrew/ and the release's SHA256SUMS. Each cask installs the macOS file on macOS
# and the Linux file for the machine's architecture on Linux. The homebrew workflow pushes them
# to the tap, narrowstacks/homebrew-flexdrum. See docs/releasing.md.
#
#   tools/release/homebrew.sh 0.2.0 dist/SHA256SUMS tap
set -eu
version=$1 sums=$2 out=$3
root=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$out/Casks"
hash_of() { # file
    sha=$(awk -v f="$1" '$2 == f || $2 == "*" f { print $1 }' "$sums")
    if [ -z "$sha" ]; then
        echo "$sums has no $1" >&2
        exit 1
    fi
    echo "$sha"
}
cask() { # name macos-file linux-file-before-arch linux-file-after-arch
    mac=$(hash_of "$2")
    x86_64=$(hash_of "$3x86_64$4")
    aarch64=$(hash_of "$3aarch64$4")
    # Without the template's own header comment (the casks have no other top-level comments).
    sed -e '/^# /d' -e "s/@VERSION@/$version/" -e "s/@SHA256_MACOS@/$mac/g" \
        -e "s/@SHA256_LINUX_X86_64@/$x86_64/" -e "s/@SHA256_LINUX_AARCH64@/$aarch64/" \
        "$root/packaging/homebrew/$1.rb" > "$out/Casks/$1.rb"
    if grep -q '@[A-Z0-9_]*@' "$out/Casks/$1.rb"; then
        echo "$out/Casks/$1.rb: a placeholder is left" >&2
        exit 1
    fi
    echo "$out/Casks/$1.rb"
}
cask flexdrum "Flexdrum-$version-macos.dmg" "Flexdrum-$version-linux-" ".AppImage"
cask flexctl "flexctl-$version-macos.zip" "flexctl-$version-linux-" ".zip"
