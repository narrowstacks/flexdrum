#!/bin/sh
# Linux, a build from source: installs the desktop entry and icon for this user, so the desktop
# shows Flexdrum's name and icon for its window (Wayland finds both through the window's app id,
# org.flexdrum.Flexdrum). The .deb installs them for everyone; an AppImage or a build from source
# gets them when Settings makes Flexdrum the app for 3F scans, or from this script.
#
#   tools/linux-desktop-entry.sh            for target/debug/flexdrum
#   tools/linux-desktop-entry.sh release    for target/release/flexdrum
#   tools/linux-desktop-entry.sh PATH       for the flexdrum program at PATH
set -eu
cd "$(dirname "$0")/.."
case "${1:-debug}" in
    debug | release) exe="$PWD/${CARGO_TARGET_DIR:-target}/${1:-debug}/flexdrum" ;;
    *) exe=$(realpath "$1") ;;
esac
[ -x "$exe" ] || { echo "error: no program at $exe (build it first)" >&2; exit 1; }
data=${XDG_DATA_HOME:-$HOME/.local/share}

# The Exec key quotes its program (Desktop Entry spec, "The Exec key").
quoted=$(printf '%s' "$exe" | sed 's/[\\"`$]/\\&/g')
mkdir -p "$data/applications"
sed "s|^Exec=.*|Exec=\"$quoted\" %F|" packaging/linux/flexdrum.desktop \
    >"$data/applications/org.flexdrum.Flexdrum.desktop"
install -Dm644 packaging/icons/flexdrum.svg "$data/icons/hicolor/scalable/apps/flexdrum.svg"
install -Dm644 packaging/icons/flexdrum.png "$data/icons/hicolor/512x512/apps/flexdrum.png"
# Desktops notice new entries by themselves; these make it immediate where the tools exist.
command -v update-desktop-database >/dev/null && update-desktop-database -q "$data/applications" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -qft "$data/icons/hicolor" || true
# KDE Plasma reads entries from its own cache: without this, a window open now keeps a "?" icon.
command -v kbuildsycoca6 >/dev/null && kbuildsycoca6 >/dev/null 2>&1 || true
echo "installed $data/applications/org.flexdrum.Flexdrum.desktop for $exe"
