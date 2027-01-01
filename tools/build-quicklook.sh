#!/bin/sh
# Builds the Quick Look extensions (3F thumbnails and previews in Finder) into an app bundle.
# Usage: tools/build-quicklook.sh <Flexdrum.app> [rust-target ...]
# Default targets are aarch64-apple-darwin and x86_64-apple-darwin (universal, checked with lipo).
# The extensions are Swift shells (crates/flexdrum-quicklook/macos) around the Rust static library
# crates/flexdrum-quicklook. They are signed with $CODESIGN_IDENTITY (default "-", ad hoc) and the
# app sandbox entitlement that macOS requires of app extensions; the caller signs the app after.
set -eu
cd "$(dirname "$0")/.."
app=${1:?usage: tools/build-quicklook.sh <Flexdrum.app> [rust-target ...]}
shift
targets=${*:-aarch64-apple-darwin x86_64-apple-darwin}
# Quick Look preview extensions with in-memory data replies need macOS 12.
min=12.0
src=crates/flexdrum-quicklook
version=$(cargo pkgid -p flexdrum | sed 's/.*[#@]//')
target_dir=${CARGO_TARGET_DIR:-target}
work=${QL_WORK:-$target_dir/quicklook}
rm -rf "$work"
mkdir -p "$work" "$app/Contents/PlugIns"

for t in $targets; do
    rustup target add "$t" >/dev/null 2>&1 || true
    MACOSX_DEPLOYMENT_TARGET=$min cargo build --profile dist --locked -p flexdrum-quicklook --target "$t"
done

# name:module:swift source dir:framework
for spec in "FlexdrumThumbnail:thumbnail:QuickLookThumbnailing" "FlexdrumPreview:preview:QuickLookUI"; do
    name=${spec%%:*}
    rest=${spec#*:}
    dir=${rest%%:*}
    framework=${rest#*:}
    slices=""
    for t in $targets; do
        arch=${t%%-*}
        out="$work/$name-$arch"
        swiftc -O -parse-as-library -application-extension -module-name "$name" \
            -target "$arch-apple-macos$min" \
            -import-objc-header "$src/include/flexdrum_quicklook.h" \
            "$src/macos/FlexdrumImage.swift" "$src/macos/$dir/"*.swift \
            "$target_dir/$t/dist/libflexdrum_quicklook.a" \
            -framework "$framework" -framework ImageIO \
            -Xlinker -dead_strip -Xlinker -e -Xlinker _NSExtensionMain -o "$out"
        # A release keeps the function names in $SYMBOLS_DIR and ships the extension without them.
        if [ -n "${SYMBOLS_DIR:-}" ]; then
            mkdir -p "$SYMBOLS_DIR/$t"
            dsymutil "$out" -o "$SYMBOLS_DIR/$t/$name.dSYM"
            tools/release/strip-macos.sh "$out" "$SYMBOLS_DIR/$t/$name.dSYM"
        fi
        slices="$slices $out"
    done
    appex="$app/Contents/PlugIns/$name.appex"
    rm -rf "$appex"
    mkdir -p "$appex/Contents/MacOS"
    # shellcheck disable=SC2086
    lipo -create -output "$appex/Contents/MacOS/$name" $slices
    sed -e "s/@VERSION@/$version/" -e "s/@MINOS@/$min/" \
        "$src/macos/$dir/Info.plist" > "$appex/Contents/Info.plist"
    if [ "$(echo $targets | wc -w)" -gt 1 ]; then
        archs=$(lipo -archs "$appex/Contents/MacOS/$name")
        case "$archs" in
            *arm64*x86_64* | *x86_64*arm64*) echo "$appex: $archs" ;;
            *) echo "$appex is not universal: $archs" >&2; exit 1 ;;
        esac
    fi
    codesign --force --sign "${CODESIGN_IDENTITY:--}" \
        --entitlements "$src/macos/extension.entitlements" "$appex" >/dev/null
done
