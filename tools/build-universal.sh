#!/bin/sh
# Builds universal (arm64 + x86_64) macOS binaries into dist/ and checks both slices are present.
# Usage: tools/build-universal.sh [package ...]   (default: flexctl flexdrum)
# When flexdrum is built it is also wrapped in dist/Flexdrum.app.
set -eu
cd "$(dirname "$0")/.."
packages=${*:-flexctl flexdrum}
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
targets="aarch64-apple-darwin x86_64-apple-darwin"
for t in $targets; do
    rustup target add "$t" >/dev/null 2>&1 || true
    for p in $packages; do
        cargo build --release --locked -p "$p" --target "$t"
    done
done
mkdir -p dist
for p in $packages; do
    lipo -create -output "dist/$p" \
        "target/aarch64-apple-darwin/release/$p" "target/x86_64-apple-darwin/release/$p"
    archs=$(lipo -archs "dist/$p")
    case "$archs" in
        *arm64*x86_64* | *x86_64*arm64*) echo "dist/$p: $archs" ;;
        *) echo "dist/$p is not universal: $archs" >&2; exit 1 ;;
    esac
done

case " $packages " in
    *" flexdrum "*)
        app="dist/Flexdrum.app"
        rm -rf "$app"
        mkdir -p "$app/Contents/MacOS"
        cp dist/flexdrum "$app/Contents/MacOS/flexdrum"
        version=$(cargo pkgid -p flexdrum | sed 's/.*[#@]//')
        cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Flexdrum</string>
    <key>CFBundleIdentifier</key><string>org.flexdrum.app</string>
    <key>CFBundleExecutable</key><string>flexdrum</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
    <key>NSHighResolutionCapable</key><true/>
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
