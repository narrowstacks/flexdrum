# Shared by the release scripts (sourced, POSIX sh). Sets:
#   root, version, build (commit count, the macOS bundle version Sparkle compares), deps (download
#   cache under target/), and exports FLEXDRUM_UPDATE_BASE and FLEXDRUM_UPDATE_KEY when
#   packaging/update.env has a key (otherwise builds have no updater).
# fetch <url> <sha256> <file>: downloads once into $deps and checks the hash.
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root" || exit 1
# A key already in the environment wins over update.env (test builds with a throwaway key).
env_base=${FLEXDRUM_UPDATE_BASE:-} env_key=${FLEXDRUM_UPDATE_KEY:-}
set -a
. "$root/tools/release/pins.env"
. "$root/packaging/update.env"
set +a
if [ -n "$env_key" ]; then
    FLEXDRUM_UPDATE_KEY=$env_key
    FLEXDRUM_UPDATE_BASE=${env_base:-$FLEXDRUM_UPDATE_BASE}
fi
if [ -z "${FLEXDRUM_UPDATE_KEY:-}" ]; then
    echo "note: packaging/update.env has no FLEXDRUM_UPDATE_KEY; building without an updater" >&2
    unset FLEXDRUM_UPDATE_BASE FLEXDRUM_UPDATE_KEY
fi
version=$(cargo pkgid -p flexdrum | sed 's/.*[#@]//')
# Needs the full history (CI: fetch-depth 0); a shallow clone would count 1.
build=$(git rev-list --count HEAD)
deps="${CARGO_TARGET_DIR:-$root/target}/release-deps"
mkdir -p "$deps" "$root/dist"

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
    else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

fetch() { # url sha256 file
    if [ ! -f "$deps/$3" ] || [ "$(sha256 "$deps/$3")" != "$2" ]; then
        curl --fail --location --silent --show-error -o "$deps/$3.part" "$1"
        got=$(sha256 "$deps/$3.part")
        if [ "$got" != "$2" ]; then
            echo "$3: SHA-256 $got, expected $2" >&2
            rm -f "$deps/$3.part"
            exit 1
        fi
        mv "$deps/$3.part" "$deps/$3"
    fi
}

# Sparkle's release (framework and tools), unpacked once; prints its folder.
get_sparkle() {
    fetch "https://github.com/sparkle-project/Sparkle/releases/download/$SPARKLE_VERSION/Sparkle-$SPARKLE_VERSION.tar.xz" \
        "$SPARKLE_SHA256" "Sparkle-$SPARKLE_VERSION.tar.xz"
    dir="$deps/Sparkle-$SPARKLE_VERSION"
    if [ ! -d "$dir" ]; then
        mkdir -p "$dir.part"
        tar -xf "$deps/Sparkle-$SPARKLE_VERSION.tar.xz" -C "$dir.part"
        mv "$dir.part" "$dir"
    fi
    echo "$dir"
}
