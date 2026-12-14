#!/bin/sh
# Builds universal (arm64 + x86_64) macOS binaries into dist/ and checks both slices are present.
# flexctl x86_64 targets macOS 10.13 (checked with tools/check-macos-min.sh); the rest targets 11.0.
# Usage: tools/build-universal.sh [package ...]   (default: flexctl flexdrum)
# When flexdrum is built it is also wrapped in dist/Flexdrum.app.
#
# The release builds the two architectures on separate runners and merges them on a third:
#   UNIVERSAL_ONLY_TARGET=<rust target>  build just that target and copy its binaries to
#                                        dist/slices/<target>/<package>, then stop
#   UNIVERSAL_SLICES=<dir>               build nothing; merge the binaries in <dir>/<target>/<package>
set -eu
cd "$(dirname "$0")/.."
packages=${*:-flexctl flexdrum}
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
# flexctl (notably `flexctl serve`) also runs on Intel Macs back to High Sierra, so its x86_64
# slice targets 10.13. arm64 starts at 11.0, and the app needs 11.0 (Metal, GPUI).
FLEXCTL_X86_TARGET="${FLEXCTL_X86_TARGET:-10.13}"
targets=${UNIVERSAL_ONLY_TARGET:-aarch64-apple-darwin x86_64-apple-darwin}
[ -n "${UNIVERSAL_SLICES:-}" ] && targets=
for t in $targets; do
    rustup target add "$t" >/dev/null 2>&1 || true
    for p in $packages; do
        if [ "$p" = flexctl ] && [ "$t" = x86_64-apple-darwin ]; then
            # Own target dir: cargo does not track the deployment target for pure Rust crates,
            # so sharing one with the 11.0 builds could reuse objects built for 11.0. The cc
            # crate for the C shim reads MACOSX_DEPLOYMENT_TARGET too.
            MACOSX_DEPLOYMENT_TARGET="$FLEXCTL_X86_TARGET" cargo build --release --locked -p "$p" \
                --target "$t" --target-dir "${CARGO_TARGET_DIR:-target}/min-$FLEXCTL_X86_TARGET"
        else
            cargo build --release --locked -p "$p" --target "$t"
        fi
    done
done
slice_path() { # package target
    if [ -n "${UNIVERSAL_SLICES:-}" ]; then
        echo "$UNIVERSAL_SLICES/$2/$1"
    elif [ "$1" = flexctl ] && [ "$2" = x86_64-apple-darwin ]; then
        echo "${CARGO_TARGET_DIR:-target}/min-$FLEXCTL_X86_TARGET/$2/release/$1"
    else
        echo "${CARGO_TARGET_DIR:-target}/$2/release/$1"
    fi
}
mkdir -p dist
if [ -n "${UNIVERSAL_ONLY_TARGET:-}" ]; then
    for p in $packages; do
        mkdir -p "dist/slices/$UNIVERSAL_ONLY_TARGET"
        cp "$(slice_path "$p" "$UNIVERSAL_ONLY_TARGET")" "dist/slices/$UNIVERSAL_ONLY_TARGET/$p"
        echo "dist/slices/$UNIVERSAL_ONLY_TARGET/$p"
    done
    exit 0
fi
for p in $packages; do
    lipo -create -output "dist/$p" \
        "$(slice_path "$p" aarch64-apple-darwin)" "$(slice_path "$p" x86_64-apple-darwin)"
    chmod +x "dist/$p" # slices from workflow artifacts lose their mode
    archs=$(lipo -archs "dist/$p")
    case "$archs" in
        *arm64*x86_64* | *x86_64*arm64*) echo "dist/$p: $archs" ;;
        *) echo "dist/$p is not universal: $archs" >&2; exit 1 ;;
    esac
    if [ "$p" = flexctl ]; then
        tools/check-macos-min.sh "dist/$p" x86_64 "$FLEXCTL_X86_TARGET"
        tools/check-macos-min.sh "dist/$p" arm64 11.0
    fi
done

case " $packages " in
    *" flexdrum "*)
        app="dist/Flexdrum.app"
        rm -rf "$app"
        mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
        cp dist/flexdrum "$app/Contents/MacOS/flexdrum"
        cp packaging/icons/flexdrum.icns "$app/Contents/Resources/flexdrum.icns"
        # macOS 26+ reads the icon named by CFBundleIconName from Assets.car (light, dark and
        # tinted looks); older releases use CFBundleIconFile.
        cp packaging/icons/Assets.car "$app/Contents/Resources/Assets.car"
        version=$(cargo pkgid -p flexdrum | sed 's/.*[#@]//')
        # Releases set FLEXDRUM_BUILD (the commit count), which Sparkle compares with the
        # appcast's sparkle:version; other builds use the version.
        cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Flexdrum</string>
    <key>CFBundleIdentifier</key><string>org.flexdrum.app</string>
    <key>CFBundleExecutable</key><string>flexdrum</string>
    <key>CFBundleIconFile</key><string>flexdrum</string>
    <key>CFBundleIconName</key><string>flexdrum</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>${FLEXDRUM_BUILD:-$version}</string>
    <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSLocalNetworkUsageDescription</key><string>Flexdrum looks for scanner hosts (flexctl serve) on your network.</string>
    <key>NSBonjourServices</key><array><string>_flexdrum._tcp</string></array>
    <!-- Editor, not the default handler (Alternate rank): Open With and Lightroom's Edit In list
         Flexdrum for exports it wrote, which open their source scan (round-trip editing). -->
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key><string>Image</string>
            <key>CFBundleTypeRole</key><string>Editor</string>
            <key>LSHandlerRank</key><string>Alternate</string>
            <key>LSItemContentTypes</key>
            <array>
                <string>public.tiff</string>
                <string>public.jpeg</string>
                <string>public.png</string>
                <string>org.webmproject.webp</string>
                <string>public.avif</string>
            </array>
        </dict>
        <!-- 3F scans: Alternate too, so installing never takes the default; Settings > Files
             makes Flexdrum the default (LaunchServices needs this declaration for that). The
             document icon is the one macOS 11+ makes from the app icon (a page with the icon on
             it), shown where Flexdrum opens 3F files and Quick Look has no thumbnail yet. -->
        <dict>
            <key>CFBundleTypeName</key><string>3F scan</string>
            <key>CFBundleTypeRole</key><string>Editor</string>
            <key>CFBundleTypeIconSystemGenerated</key><integer>1</integer>
            <key>LSHandlerRank</key><string>Alternate</string>
            <key>LSItemContentTypes</key>
            <array>
                <string>com.hasselblad.fff-raw-image</string>
                <string>org.flexdrum.3f-scan</string>
            </array>
        </dict>
    </array>
    <!-- The ".3f" spelling of 3F scan files has no system type (".fff" is already
         com.hasselblad.fff-raw-image), so declare one for the Quick Look extensions. -->
    <key>UTExportedTypeDeclarations</key>
    <array>
        <dict>
            <key>UTTypeIdentifier</key><string>org.flexdrum.3f-scan</string>
            <key>UTTypeDescription</key><string>3F scan</string>
            <key>UTTypeConformsTo</key>
            <array>
                <string>public.image</string>
            </array>
            <key>UTTypeTagSpecification</key>
            <dict>
                <key>public.filename-extension</key>
                <array>
                    <string>3f</string>
                </array>
            </dict>
        </dict>
    </array>
</dict>
</plist>
PLIST
        # Finder thumbnails and Quick Look previews for 3F files (app extensions in PlugIns).
        tools/build-quicklook.sh "$app"
        codesign --force --sign "${CODESIGN_IDENTITY:--}" "$app" >/dev/null 2>&1 || true
        echo "$app"
        ;;
esac
