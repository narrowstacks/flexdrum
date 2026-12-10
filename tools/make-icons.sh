#!/bin/sh
# Renders packaging/icons/flexdrum.svg to the per-OS icon files, which are committed so release
# builds need no SVG tools: flexdrum.icns (macOS), flexdrum.ico (Windows), flexdrum.png (Linux,
# 512 px). Needs rsvg-convert and ImageMagick (brew install librsvg imagemagick); iconutil is
# part of macOS.
set -eu
cd "$(dirname "$0")/../packaging/icons"
work=$(mktemp -d "${TMPDIR:-/tmp}/flexdrum-icons.XXXXXX")
trap 'rm -rf "$work"' EXIT
png() { rsvg-convert -w "$1" -h "$1" flexdrum.svg -o "$2"; }

set_dir="$work/flexdrum.iconset"
mkdir "$set_dir"
for s in 16 32 128 256 512; do
    png "$s" "$set_dir/icon_${s}x${s}.png"
    png $((s * 2)) "$set_dir/icon_${s}x${s}@2x.png"
done
iconutil -c icns "$set_dir" -o flexdrum.icns

for s in 16 24 32 48 64 128 256; do png "$s" "$work/ico-$s.png"; done
magick "$work"/ico-16.png "$work"/ico-24.png "$work"/ico-32.png "$work"/ico-48.png \
    "$work"/ico-64.png "$work"/ico-128.png "$work"/ico-256.png flexdrum.ico

png 512 flexdrum.png
ls -l flexdrum.icns flexdrum.ico flexdrum.png
