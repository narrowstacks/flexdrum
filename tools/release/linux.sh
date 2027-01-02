#!/bin/sh
# Builds the Linux release for this machine's architecture (x86_64 or aarch64):
#   dist/Flexdrum-<version>-linux-<arch>.AppImage, dist/flexdrum_<version>_<debarch>.deb and
#   dist/flexctl-<version>-linux-<arch>.zip (flexctl alone), and
#   dist/symbols-<version>-linux-<arch>.zip (the function names for crash reports)
# Build on the oldest distribution the release supports (CI: Ubuntu 22.04), since the binaries
# need that glibc or newer. See docs/releasing.md.
set -eu
. "$(dirname "$0")/common.sh"

arch=$(uname -m)
case "$arch" in
    x86_64) debarch=amd64 ;;
    aarch64 | arm64) arch=aarch64 debarch=arm64 ;;
    *) echo "unsupported architecture: $arch" >&2; exit 1 ;;
esac
cargo build --profile dist --locked -p flexdrum -p flexctl -p flexdrum-host

# The files both packages carry, laid out under /usr.
install_usr() { # destination root
    install -Dm755 "$bin/flexdrum" "$1/usr/bin/flexdrum"
    install -Dm755 "$bin/flexctl" "$1/usr/bin/flexctl"
    install -Dm755 "$bin/flexdrum-host" "$1/usr/bin/flexdrum-host"
    install -Dm644 packaging/linux/flexdrum.desktop "$1/usr/share/applications/org.flexdrum.Flexdrum.desktop"
    install -Dm644 packaging/linux/org.flexdrum.Flexdrum.xml "$1/usr/share/mime/packages/org.flexdrum.Flexdrum.xml"
    install -Dm644 packaging/icons/flexdrum.svg "$1/usr/share/icons/hicolor/scalable/apps/flexdrum.svg"
    install -Dm644 packaging/icons/flexdrum.png "$1/usr/share/icons/hicolor/512x512/apps/flexdrum.png"
    install -Dm644 packaging/linux/60-flexdrum.rules "$1/usr/share/flexdrum/60-flexdrum.rules"
    install -Dm644 LICENSE "$1/usr/share/doc/flexdrum/copyright"
    install -Dm644 THIRD-PARTY-LICENSES.txt "$1/usr/share/doc/flexdrum/THIRD-PARTY-LICENSES.txt"
}

work=$(mktemp -d "${TMPDIR:-/tmp}/flexdrum-linux.XXXXXX")
trap 'rm -rf "$work"' EXIT

# What ships has no function names. They go to a .debug file, which gdb and others match to the
# program by its build ID.
bin="$work/bin" sym="$work/symbols"
mkdir -p "$bin" "$sym"
build_id() { readelf -n "$1" | awk '/Build ID/ { print $3 }'; }
for p in flexdrum flexctl flexdrum-host; do
    built="${CARGO_TARGET_DIR:-target}/dist/$p"
    objcopy --only-keep-debug "$built" "$sym/$p.debug"
    strip -o "$bin/$p" "$built"
    objcopy --add-gnu-debuglink="$sym/$p.debug" "$bin/$p"
    id=$(build_id "$bin/$p")
    if [ -z "$id" ] || [ "$id" != "$(build_id "$sym/$p.debug")" ]; then
        echo "error: the symbols do not match $p (build ID '$id')" >&2
        exit 1
    fi
    nm "$sym/$p.debug" | grep -q flexdrum || { echo "error: $p.debug has no function names" >&2; exit 1; }
done
symbols="$root/dist/symbols-$version-linux-$arch.zip"
rm -f "$symbols"
(cd "$sym" && python3 -m zipfile -c "$symbols" flexdrum.debug flexctl.debug flexdrum-host.debug)

# AppImage. GPUI's system libraries (Vulkan, Wayland/X11, xkbcommon, fontconfig) come from the
# host, as on every desktop; nothing is bundled.
appdir="$work/Flexdrum.AppDir"
install_usr "$appdir"
# Named like the installed entry, so tools that copy it out (Homebrew's app_image) and the
# app's "open scans here" use the same desktop file ID.
cp packaging/linux/flexdrum.desktop "$appdir/org.flexdrum.Flexdrum.desktop"
cp packaging/icons/flexdrum.png "$appdir/flexdrum.png"
ln -s usr/bin/flexdrum "$appdir/AppRun"
fetch "https://github.com/AppImage/appimagetool/releases/download/$APPIMAGETOOL_VERSION/appimagetool-$arch.AppImage" \
    "$(eval echo "\$APPIMAGETOOL_SHA256_$arch")" "appimagetool-$APPIMAGETOOL_VERSION-$arch.AppImage"
tool="$deps/appimagetool-$APPIMAGETOOL_VERSION-$arch.AppImage"
chmod +x "$tool"
appimage="dist/Flexdrum-$version-linux-$arch.AppImage"
# Without FUSE (containers, CI) the tool runs from its extracted copy.
ARCH=$arch APPIMAGE_EXTRACT_AND_RUN=1 "$tool" --no-appstream "$appdir" "$appimage"

# .deb: installs the udev rule so the scanner works without root.
deb="$work/deb"
install_usr "$deb"
install -Dm644 packaging/linux/60-flexdrum.rules "$deb/usr/lib/udev/rules.d/60-flexdrum.rules"
# And what finds a SCSI scanner that was turned on after the computer, also without root.
install -Dm755 crates/flextight-transport/src/rescan-scsi.sh "$deb/usr/lib/flexdrum/rescan-scsi"
install -Dm644 packaging/linux/org.flexdrum.rescan-scsi.policy "$deb/usr/share/polkit-1/actions/org.flexdrum.rescan-scsi.policy"
mkdir -p "$deb/DEBIAN"
size=$(du -sk "$deb/usr" | cut -f1)
cat > "$deb/DEBIAN/control" <<CONTROL
Package: flexdrum
Version: $version
Architecture: $debarch
Maintainer: Flexdrum <noreply@users.noreply.github.com>
Installed-Size: $size
Depends: libc6 (>= 2.35), libvulkan1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libfontconfig1, libfreetype6, libx11-xcb1, libxcb1, curl
Recommends: mesa-vulkan-drivers, pkexec | policykit-1
Section: graphics
Priority: optional
Homepage: https://github.com/narrowstacks/flexdrum
Description: Scanning and film conversion for Flextight scanners
 Flexdrum previews, scans and converts film on Hasselblad/Imacon Flextight scanners.
 An independent rebuild, not made or endorsed by Hasselblad.
CONTROL
cat > "$deb/DEBIAN/postinst" <<'POSTINST'
#!/bin/sh
set -e
if [ "$1" = configure ] && command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload-rules || true
    udevadm trigger --subsystem-match=scsi_generic || true
fi
POSTINST
chmod 755 "$deb/DEBIAN/postinst"
debfile="dist/flexdrum_${version}_$debarch.deb"
dpkg-deb --root-owner-group --build "$deb" "$debfile"
# flexctl on its own, for `flexctl self-update` and packaging/install/install.sh;
# tools/release/flexctl.py adds the update signature when publishing.
cli_zip="$root/dist/flexctl-$version-linux-$arch.zip"
rm -f "$cli_zip"
(cd "$bin" && python3 -m zipfile -c "$cli_zip" flexctl)
echo "$appimage"
echo "$debfile"
echo "$cli_zip"
echo "$symbols"
