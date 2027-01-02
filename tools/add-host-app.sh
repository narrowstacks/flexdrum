#!/bin/sh
# Puts the program behind Share this scanner (crates/flexdrum-host) in Flexdrum.app, as an
# application of its own in Contents/Helpers: macOS then asks for the local network in its name, and
# it has no Dock icon. Signs it and the app again ($CODESIGN_IDENTITY, default ad hoc).
# Usage: tools/add-host-app.sh <Flexdrum.app> <flexdrum-host binary>
set -eu
cd "$(dirname "$0")/.."
app=${1:?usage: tools/add-host-app.sh <Flexdrum.app> <flexdrum-host binary>}
bin=${2:?usage: tools/add-host-app.sh <Flexdrum.app> <flexdrum-host binary>}
host="$app/Contents/Helpers/Flexdrum Host.app"
rm -rf "$host"
mkdir -p "$host/Contents/MacOS" "$host/Contents/Resources"
cp "$bin" "$host/Contents/MacOS/flexdrum-host"
chmod +x "$host/Contents/MacOS/flexdrum-host"
cp packaging/icons/flexdrum.icns "$host/Contents/Resources/flexdrum.icns"
version=$(cargo pkgid -p flexdrum-host | sed 's/.*[#@]//')
cat > "$host/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Flexdrum Host</string>
    <key>CFBundleIdentifier</key><string>org.flexdrum.app.host</string>
    <key>CFBundleExecutable</key><string>flexdrum-host</string>
    <key>CFBundleIconFile</key><string>flexdrum</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>${FLEXDRUM_BUILD:-$version}</string>
    <key>LSMinimumSystemVersion</key><string>10.13</string>
    <key>LSUIElement</key><true/>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSLocalNetworkUsageDescription</key><string>Flexdrum shares this scanner with other computers on your network.</string>
    <key>NSBonjourServices</key><array><string>_flexdrum._tcp</string></array>
</dict>
</plist>
PLIST
for a in "$host" "$app"; do
    codesign --force --sign "${CODESIGN_IDENTITY:--}" "$a" >/dev/null 2>&1 || true
done
echo "$host"
