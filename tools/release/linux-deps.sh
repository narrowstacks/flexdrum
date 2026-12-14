#!/bin/sh
# Installs the Debian/Ubuntu packages Flexdrum builds against on Linux: GPUI's system libraries
# (xkbcommon, Wayland, Vulkan, fontconfig, X11/xcb, ALSA) and the C dependencies' build tools.
# One list for the release (release.yml) and CI (ci.yml). Needs sudo.
set -eu
# GitHub's runner images add Microsoft's apt repository (packages.microsoft.com), which none of
# these packages come from. It sometimes answers 403 and fails `apt-get update`, so drop it on CI.
if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
    for f in $(grep -l packages.microsoft.com /etc/apt/sources.list.d/* 2>/dev/null || true); do
        sudo rm -f "$f"
    done
fi
sudo apt-get update
sudo apt-get install -y --no-install-recommends pkg-config cmake clang \
    libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev \
    libfontconfig-dev libfreetype-dev libx11-xcb-dev libxcb1-dev libasound2-dev \
    libssl-dev libzstd-dev
