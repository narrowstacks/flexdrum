#!/bin/sh
# Installs the Debian/Ubuntu packages Flexdrum builds against on Linux: GPUI's system libraries
# (xkbcommon, Wayland, Vulkan, fontconfig, X11/xcb, ALSA) and the C dependencies' build tools.
# One list for the release (release.yml) and CI (ci.yml). Needs sudo.
set -eu
sudo apt-get update
sudo apt-get install -y --no-install-recommends pkg-config cmake clang \
    libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev \
    libfontconfig-dev libfreetype-dev libx11-xcb-dev libxcb1-dev libasound2-dev \
    libssl-dev libzstd-dev
