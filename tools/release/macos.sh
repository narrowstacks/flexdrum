#!/bin/sh
# Builds the macOS release: universal Flexdrum.app with Sparkle and flexctl inside, signed,
# notarised and stapled, in dist/Flexdrum-<version>-macos.dmg, and flexctl alone in
# dist/flexctl-<version>-macos.zip. The function names for crash reports go to
# dist/symbols-<version>-macos.zip. See docs/releasing.md.
#
# Signing and notarisation are optional, so the script also runs before the certificates exist:
#   CODESIGN_IDENTITY  "Developer ID Application: ..." (unset: ad-hoc signature, no notarisation)
#   NOTARY_PROFILE     a notarytool keychain profile (xcrun notarytool store-credentials), or
#   NOTARY_KEY_PATH, NOTARY_KEY_ID, NOTARY_ISSUER_ID   an App Store Connect API key (.p8) for CI
set -eu
. "$(dirname "$0")/common.sh"

FLEXDRUM_BUILD=$build tools/build-universal.sh flexctl flexdrum-host flexdrum
symbols="dist/symbols-$version-macos.zip"
rm -f "$symbols"
ditto -c -k dist/symbols "$symbols"
app="dist/Flexdrum.app"
cp dist/flexctl "$app/Contents/MacOS/flexctl"

plist="$app/Contents/Info.plist"
pb() { /usr/libexec/PlistBuddy -c "$1" "$plist"; }
if [ -n "${FLEXDRUM_UPDATE_KEY:-}" ]; then
    sparkle=$(get_sparkle)
    mkdir -p "$app/Contents/Frameworks"
    rm -rf "$app/Contents/Frameworks/Sparkle.framework"
    ditto "$sparkle/Sparkle.framework" "$app/Contents/Frameworks/Sparkle.framework"
    # A Sparkle that needs a newer macOS than the app does not load there, and those Macs get no
    # updates (Sparkle 2.10 and later need macOS 12).
    min=$(pb "Print :LSMinimumSystemVersion")
    for arch in arm64 x86_64; do
        tools/check-macos-min.sh "$app/Contents/Frameworks/Sparkle.framework/Sparkle" "$arch" "$min"
    done
    pb "Add :SUFeedURL string $FLEXDRUM_UPDATE_BASE/appcast.xml"
    pb "Add :SUPublicEDKey string $FLEXDRUM_UPDATE_KEY"
    # The app's own setting (About > Check for updates automatically) asks nothing, so neither
    # does Sparkle; it starts on and the app passes the user's choice to Sparkle at launch.
    pb "Add :SUEnableAutomaticChecks bool true"
fi

identity="${CODESIGN_IDENTITY:--}"
if [ "$identity" = - ]; then
    sign() { codesign --force --sign - "$@"; }
else
    sign() { codesign --force --sign "$identity" --options runtime --timestamp "$@"; }
fi
# Inside out: Sparkle's helpers (as Sparkle's documentation lists them), the Quick Look
# extensions with their sandbox entitlement, flexctl, the sharing program, then the app.
fw="$app/Contents/Frameworks/Sparkle.framework"
if [ -d "$fw" ]; then
    sign "$fw/Versions/B/XPCServices/Installer.xpc"
    sign --preserve-metadata=entitlements "$fw/Versions/B/XPCServices/Downloader.xpc"
    sign "$fw/Versions/B/Autoupdate"
    sign "$fw/Versions/B/Updater.app"
    sign "$fw"
fi
for appex in "$app"/Contents/PlugIns/*.appex; do
    [ -d "$appex" ] && sign --entitlements crates/flexdrum-quicklook/macos/extension.entitlements "$appex"
done
sign "$app/Contents/MacOS/flexctl"
sign "$app/Contents/Helpers/Flexdrum Host.app"
sign "$app"
codesign --verify --deep --strict "$app"

notarize() { # file
    if [ -n "${NOTARY_PROFILE:-}" ]; then
        result=$(xcrun notarytool submit "$1" --keychain-profile "$NOTARY_PROFILE" --wait)
    else
        for v in NOTARY_KEY_PATH NOTARY_KEY_ID NOTARY_ISSUER_ID; do
            eval "[ -n \"\${$v:-}\" ]" || { echo "error: $v is empty; notarising with an API key needs NOTARY_KEY_PATH, NOTARY_KEY_ID and NOTARY_ISSUER_ID" >&2; exit 1; }
        done
        result=$(xcrun notarytool submit "$1" --key "$NOTARY_KEY_PATH" --key-id "$NOTARY_KEY_ID" \
            --issuer "$NOTARY_ISSUER_ID" --wait)
    fi
    echo "$result"
    # notarytool can exit 0 for a rejected submission; `xcrun notarytool log <id>` says why.
    case "$result" in
        *"status: Accepted"*) ;;
        *) echo "error: $1 was not accepted for notarisation" >&2; exit 1 ;;
    esac
}
can_notarize=false
if [ "$identity" != - ] && { [ -n "${NOTARY_PROFILE:-}" ] || [ -n "${NOTARY_KEY_PATH:-}" ]; }; then
    can_notarize=true
fi
if $can_notarize; then
    # The app first, so the copy Sparkle unpacks carries its own ticket.
    ditto -c -k --keepParent "$app" dist/notarize-app.zip
    notarize dist/notarize-app.zip
    rm dist/notarize-app.zip
    xcrun stapler staple "$app"
    xcrun stapler validate "$app"
fi

# flexctl on its own, for `flexctl self-update` and packaging/install/install.sh: the signed copy
# from the app, zipped; tools/release/flexctl.py adds the update signature when publishing.
cli_zip="dist/flexctl-$version-macos.zip"
cli=$(mktemp -d "${TMPDIR:-/tmp}/flexctl-zip.XXXXXX")
cp "$app/Contents/MacOS/flexctl" "$cli/flexctl"
rm -f "$cli_zip"
ditto -c -k --norsrc --noextattr --noacl "$cli/flexctl" "$cli_zip"
rm -rf "$cli"
if $can_notarize; then
    notarize "$cli_zip"
fi

dmg="dist/Flexdrum-$version-macos.dmg"
stage=$(mktemp -d "${TMPDIR:-/tmp}/flexdrum-dmg.XXXXXX")
trap 'rm -rf "$stage"' EXIT
ditto "$app" "$stage/Flexdrum.app"
ln -s /Applications "$stage/Applications"
rm -f "$dmg"
hdiutil create -quiet -volname Flexdrum -srcfolder "$stage" -fs HFS+ -format UDZO "$dmg"
if [ "$identity" != - ]; then
    codesign --force --sign "$identity" --timestamp "$dmg"
fi
if $can_notarize; then
    notarize "$dmg"
    xcrun stapler staple "$dmg"
    xcrun stapler validate "$dmg"
    spctl --assess --type open --context context:primary-signature --verbose "$dmg"
else
    echo "note: not notarised (set CODESIGN_IDENTITY and NOTARY_PROFILE or NOTARY_KEY_PATH)" >&2
fi
echo "$dmg"
echo "$cli_zip"
echo "$symbols"
