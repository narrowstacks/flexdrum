#!/bin/sh
# Wraps a flexdrum binary in an app bundle: Info.plist, icon, Quick Look extensions, signature
# ($CODESIGN_IDENTITY, default ad hoc). Shared by tools/build-universal.sh and tools/dev-build.sh.
# Usage: tools/make-app.sh <Flexdrum.app> <flexdrum binary> [rust-target ...]
# The rust targets are the Quick Look extensions' architectures (default: arm64 and x86_64).
set -eu
cd "$(dirname "$0")/.."
app=${1:?usage: tools/make-app.sh <Flexdrum.app> <flexdrum binary> [rust-target ...]}
bin=${2:?usage: tools/make-app.sh <Flexdrum.app> <flexdrum binary> [rust-target ...]}
shift 2
ql_targets=$*
MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/flexdrum"
cp packaging/icons/flexdrum.icns "$app/Contents/Resources/flexdrum.icns"
# macOS 26+ reads the icon named by CFBundleIconName from Assets.car (light, dark and
# tinted looks); older releases use CFBundleIconFile.
cp packaging/icons/Assets.car "$app/Contents/Resources/Assets.car"
cp LICENSE THIRD-PARTY-LICENSES.txt "$app/Contents/Resources/"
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
# shellcheck disable=SC2086
tools/build-quicklook.sh "$app" $ql_targets
codesign --force --sign "${CODESIGN_IDENTITY:--}" "$app" >/dev/null 2>&1 || true
echo "$app"
