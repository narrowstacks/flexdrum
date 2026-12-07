#!/bin/sh
# Builds the Quick Look extensions for this Mac's architecture into a throwaway app, registers it,
# and asks Quick Look for the thumbnail of a synthetic 3F, exactly as Finder does
# (QLThumbnailGenerator). Needs macOS 12+; unregisters and cleans up afterwards.
# Usage: tools/test-quicklook.sh [out.png]   (default: target/quicklook-test/thumbnail.png)
set -eu
cd "$(dirname "$0")/.."
work=$(pwd)/target/quicklook-test
png=${1:-$work/thumbnail.png}
case "$(uname -m)" in arm64) triple=aarch64-apple-darwin ;; *) triple=x86_64-apple-darwin ;; esac
lsr=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
app=$work/Flexdrum.app
rm -rf "$work"
mkdir -p "$app/Contents/MacOS" "$(dirname "$png")"

# The app's Info.plist taken from the packaging script.
version=$(cargo pkgid -p flexdrum | sed 's/.*[#@]//')
sed -n '/^<?xml/,/^PLIST$/p' tools/build-universal.sh | sed '$d' \
    | sed -e "s/\$version/$version/" -e 's/\$MACOSX_DEPLOYMENT_TARGET/11.0/' > "$app/Contents/Info.plist"
cp /usr/bin/true "$app/Contents/MacOS/flexdrum"

QL_WORK=$work/build tools/build-quicklook.sh "$app" "$triple"
codesign --force --sign - "$app" >/dev/null 2>&1
cargo run -q -p flexdrum-quicklook --example synthetic_3f -- "$work/sample.fff" 2400 1600
swiftc -O crates/flexdrum-quicklook/macos/test/thumbnail-probe.swift -o "$work/thumbnail-probe"

cleanup() {
    pluginkit -r "$app/Contents/PlugIns/FlexdrumThumbnail.appex" 2>/dev/null || true
    pluginkit -r "$app/Contents/PlugIns/FlexdrumPreview.appex" 2>/dev/null || true
    "$lsr" -u "$app" >/dev/null 2>&1 || true
}
trap cleanup EXIT
"$lsr" -f -R -trusted "$app"
pluginkit -a "$app/Contents/PlugIns/FlexdrumThumbnail.appex"
pluginkit -a "$app/Contents/PlugIns/FlexdrumPreview.appex"
pluginkit -e use -i org.flexdrum.app.quicklook-thumbnail
# Probes both spellings: .fff (macOS's Hasselblad raw type) and .3f (the type the app declares).
probe() {
    for ext in fff 3f; do
        cp "$work/sample.fff" "$work/sample$1.$ext"
        out=$png
        [ "$ext" = 3f ] && out=${png%.png}-3f.png
        "$work/thumbnail-probe" "$work/sample$1.$ext" "$out" || return 1
    done
}
for try in 1 2 3; do
    if probe "$try"; then echo "ok: $png"; exit 0; fi
    sleep 3
done
# The per-user thumbnail agent can keep a stale extension list after an app was registered,
# unregistered and registered again. It restarts on demand, so restart it and try once more.
echo "retrying with a restarted thumbnail agent" >&2
pkill -9 -f com.apple.quicklook.ThumbnailsAgent || true
sleep 2
if probe 4; then echo "ok: $png"; exit 0; fi
echo "no Flexdrum thumbnail from Quick Look" >&2
exit 1
