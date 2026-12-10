#!/bin/sh
# Installs flexctl, Flexdrum's command-line tool, from the latest release on macOS (10.13 and
# later) or Linux (x86_64, aarch64; glibc 2.35 or later):
#
#   curl -fsSL https://github.com/narrowstacks/flexdrum/releases/latest/download/install.sh | sh
#
# It installs to /usr/local/bin when that folder is writable, else ~/.local/bin; set
# FLEXCTL_INSTALL_DIR to choose. Afterwards `flexctl self-update` keeps it current. The
# download is checked against the SHA-256 in the release's flexctl.json, and self-update checks
# each later version's release signature. Needs only curl, shasum or sha256sum, and unzip or
# python3. Windows: install.ps1.
set -eu

base=${FLEXCTL_RELEASE_URL:-https://github.com/narrowstacks/flexdrum/releases/latest/download}

fail() {
    echo "flexctl install: $*" >&2
    exit 1
}

case "$(uname -s)" in
    Darwin) platform=macos ;;
    Linux)
        case "$(uname -m)" in
            x86_64 | amd64) platform=linux-x86_64 ;;
            aarch64 | arm64) platform=linux-aarch64 ;;
            *) fail "no flexctl build for $(uname -m)" ;;
        esac
        ;;
    *) fail "unsupported system $(uname -s); on Windows use install.ps1" ;;
esac

tmp=$(mktemp -d 2>/dev/null || mktemp -d -t flexctl)
trap 'rm -rf "$tmp"' EXIT INT TERM

curl -fsSL "$base/flexctl.json" -o "$tmp/flexctl.json" ||
    fail "could not read $base/flexctl.json"
# flexctl.json has one platform per line: "macos": {"name": "...", "size": N, "sha256": "..."}
line=$(grep "\"$platform\"" "$tmp/flexctl.json") ||
    fail "the latest release has no flexctl for $platform"
version=$(sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' "$tmp/flexctl.json")
name=$(echo "$line" | sed -n 's/.*"name": *"\([^"]*\)".*/\1/p')
want=$(echo "$line" | sed -n 's/.*"sha256": *"\([0-9a-f]*\)".*/\1/p')
[ -n "$name" ] && [ -n "$want" ] || fail "could not read flexctl.json"

echo "Downloading flexctl $version for $platform"
curl -fL --progress-bar "$base/$name" -o "$tmp/$name" || fail "could not download $name"
if command -v sha256sum >/dev/null 2>&1; then
    got=$(sha256sum "$tmp/$name" | cut -d' ' -f1)
else
    got=$(shasum -a 256 "$tmp/$name" | cut -d' ' -f1)
fi
[ "$got" = "$want" ] || fail "$name is damaged (SHA-256 $got, expected $want)"

mkdir "$tmp/x"
if command -v unzip >/dev/null 2>&1; then
    unzip -q "$tmp/$name" -d "$tmp/x"
elif command -v python3 >/dev/null 2>&1; then
    python3 -m zipfile -e "$tmp/$name" "$tmp/x"
else
    fail "needs unzip or python3 to unpack the download"
fi
[ -f "$tmp/x/flexctl" ] || fail "$name has no flexctl in it"
chmod 755 "$tmp/x/flexctl"
"$tmp/x/flexctl" --version >/dev/null 2>&1 || fail "the downloaded flexctl does not run on this machine"

if [ -n "${FLEXCTL_INSTALL_DIR:-}" ]; then
    dir=$FLEXCTL_INSTALL_DIR
elif [ -d /usr/local/bin ] && [ -w /usr/local/bin ]; then
    dir=/usr/local/bin
else
    dir=$HOME/.local/bin
fi
mkdir -p "$dir" || fail "cannot create $dir"
# Copy next to the target, then rename over it, so a running flexctl serve keeps its copy.
cp "$tmp/x/flexctl" "$dir/.flexctl.new" 2>/dev/null ||
    fail "cannot write to $dir; set FLEXCTL_INSTALL_DIR, or run: curl -fsSL $base/install.sh | sudo sh"
mv -f "$dir/.flexctl.new" "$dir/flexctl"
echo "Installed $("$dir/flexctl" --version) to $dir/flexctl"

case ":$PATH:" in
    *":$dir:"*) ;;
    *) echo "Add $dir to your PATH, for example: echo 'export PATH=\"$dir:\$PATH\"' >> ~/.profile" ;;
esac
other=$(command -v flexctl 2>/dev/null || true)
if [ -n "$other" ] && [ "$other" != "$dir/flexctl" ]; then
    echo "Note: $other comes first in your PATH and is a different copy."
fi
echo "Update it later with: flexctl self-update"
