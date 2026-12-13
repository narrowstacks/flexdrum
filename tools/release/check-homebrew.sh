#!/bin/sh
# Checks the Homebrew cask templates: fills them in with tools/release/homebrew.sh from made-up
# hashes, puts them in a scratch tap, and runs `brew style` and `brew info` on them. Needs
# Homebrew (CI: the copy on the Ubuntu runner). See docs/releasing.md.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/flexdrum-brew.XXXXXX")
trap 'rm -rf "$work"' EXIT
version=0.0.0
i=0
for f in "Flexdrum-$version-macos.dmg" "Flexdrum-$version-linux-x86_64.AppImage" \
    "Flexdrum-$version-linux-aarch64.AppImage" "flexctl-$version-macos.zip" \
    "flexctl-$version-linux-x86_64.zip" "flexctl-$version-linux-aarch64.zip"; do
    i=$((i + 1))
    printf '%064d  %s\n' "$i" "$f"
done > "$work/SHA256SUMS"
tap="$(brew --repository)/Library/Taps/flexdrum-check/homebrew-casks"
rm -rf "$tap"
"$root/tools/release/homebrew.sh" "$version" "$work/SHA256SUMS" "$tap" >/dev/null
trap 'rm -rf "$work" "$(dirname "$tap")"' EXIT
# The Linux cask depends on the tap's flexctl by its full name.
sed -i.bak 's|narrowstacks/flexdrum/flexctl|flexdrum-check/casks/flexctl|' "$tap/Casks/flexdrum.rb"
rm -f "$tap/Casks/"*.bak
export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_FROM_API=1 HOMEBREW_NO_ANALYTICS=1
brew trust flexdrum-check/casks
brew style --cask flexdrum-check/casks/flexdrum flexdrum-check/casks/flexctl
# Loads each cask for every OS and architecture, not only this runner's.
for c in flexdrum flexctl; do
    brew info --cask "flexdrum-check/casks/$c"
    brew info --cask --json=v2 --variations "flexdrum-check/casks/$c" > "$work/$c.json"
done
python3 - "$work" "$version" <<'PY'
import json, sys
work, v = sys.argv[1], sys.argv[2]
base = f"https://github.com/narrowstacks/flexdrum/releases/download/v{v}/"
want = {
    "flexdrum": {f"Flexdrum-{v}-macos.dmg", f"Flexdrum-{v}-linux-x86_64.AppImage", f"Flexdrum-{v}-linux-aarch64.AppImage"},
    "flexctl": {f"flexctl-{v}-macos.zip", f"flexctl-{v}-linux-x86_64.zip", f"flexctl-{v}-linux-aarch64.zip"},
}
for name, files in want.items():
    cask = json.load(open(f"{work}/{name}.json"))["casks"][0]
    urls = {cask["url"]} | {x["url"] for x in cask.get("variations", {}).values() if "url" in x}
    got = {u.removeprefix(base) for u in urls}
    if got != files:
        sys.exit(f"{name}: the variations download {sorted(got)}, expected {sorted(files)}")
    print(f"{name}: {', '.join(sorted(got))}")
PY
