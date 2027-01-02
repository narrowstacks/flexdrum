# Flexdrum's developer commands. Run `just` to list them, `just <recipe> [args]` to run one.
# Needs just 1.31 or later (`brew install just`, `cargo install just`, `winget install Casey.Just`).
#
# The recipes are thin: the work stays in the scripts under tools/, which CI and the release
# workflow call directly, so a runner needs no just. On Windows, just runs recipes with `sh`
# (Git for Windows has one); the Windows release recipe hands over to pwsh.

set positional-arguments

[private]
default:
    @just --list --unsorted

# ---------------------------------------------------------------------------------------------
# Develop

# Run the app. `just run --simulator` connects the built-in 848 simulator.
[group('develop')]
run *args:
    cargo run -p flexdrum --bin flexdrum -- "$@"

# Run the app connected to the built-in 848 simulator.
[group('develop')]
sim *args:
    cargo run -p flexdrum --bin flexdrum -- --simulator "$@"

# Run flexctl, the command line tool (docs/cli.md). `just flexctl scan --sim -o scan.fff`
[group('develop')]
flexctl *args:
    cargo run -p flexctl -- "$@"

# Format every crate.
[group('develop')]
fmt:
    cargo fmt

# ---------------------------------------------------------------------------------------------
# Check

# Everything a commit must pass (CLAUDE.md): em dashes, format, clippy and the UI text checks.
[group('check')]
check: check-em-dash fmt-check clippy ui-text

# Fail if any text file has an em dash.
[group('check')]
check-em-dash:
    tools/check-em-dash.sh

# The fast checks on what this branch changed (the Stop hook in cloud sessions runs it).
[group('check')]
check-changed:
    tools/check-changed.sh

# Fail if any file is not formatted.
[group('check')]
fmt-check:
    cargo fmt --check

# Clippy, warnings as errors. No args: every crate. `just clippy -p flextight` for one.
[group('check')]
clippy *args:
    if [ $# -eq 0 ]; then set -- --workspace; fi; cargo clippy --all-targets "$@" -- -D warnings

# The UI text checks: ASD-STE100 rules and the Fluent messages (docs/style/ui-text.md).
[group('check')]
ui-text:
    cargo test -p flexdrum --lib i18n

# Tests. No args: the whole workspace. `just test -p flexdrum-imaging it8` for one crate or filter.
[group('check')]
test *args:
    if [ $# -eq 0 ]; then cargo test --workspace; else cargo test "$@"; fi

# Type-check the per-OS code (app platform/, imaging host/) for Windows and Linux.
[group('check')]
check-platform:
    tools/check-platform.sh

# Installs and removes the scanner host's startup service for real, with the simulator.
test-host:
    tools/test-host.sh

# Fail if a Rust crate in the release builds is not in THIRD-PARTY-LICENSES.txt.
[group('check')]
check-licenses:
    tools/gen-licenses.py --check

# Write THIRD-PARTY-LICENSES.txt again, after a new crate or a change to packaging/licenses/.
[group('develop')]
licenses:
    tools/gen-licenses.py

# The offscreen UI suite (tests/ui). `just ui-test SCRIPT [--size WxH]` runs one script.
[group('check')]
ui-test *args:
    tools/ui-test.sh "$@"

# UITEST_FEATURES=gpui-fast builds on GPUI Fast. NAME is tools/bench/NAME.txt or a path.
# Frame-cost benchmark, release build (docs/perf/). `just bench viewer --scale 2`
[group('check')]
bench name *args:
    #!/bin/sh
    set -eu
    script=$1; shift
    [ -f "$script" ] || script=tools/bench/$script.txt
    cargo build -q --release -p flexdrum --features "ui-test ${UITEST_FEATURES:-}" --bin flexdrum-uitest
    FLEXDRUM_BENCH_NATURAL=1 "${CARGO_TARGET_DIR:-target}/release/flexdrum-uitest" "$@" "$script"

# Check, test and pack the Stream Deck plugin into dist/ (needs Node 22.18 or later).
[group('check')]
streamdeck:
    tools/streamdeck.sh

# ---------------------------------------------------------------------------------------------
# Assets

# Render the icon files from packaging/icons/flexdrum.svg (needs rsvg-convert, ImageMagick).
[group('assets')]
icons:
    tools/make-icons.sh

# Check the committed icon files match their sources.
[group('assets')]
check-icons:
    tools/check-icons.sh

# Write the included themes (crates/flexdrum/assets/themes) from their palettes.
[group('assets')]
themes:
    python3 tools/gen-themes.py

# ---------------------------------------------------------------------------------------------
# Platform

# macOS: universal (arm64 + x86_64) binaries and Flexdrum.app in dist/. Default: flexctl flexdrum.
[group('platform')]
universal *packages:
    tools/build-universal.sh "$@"

# macOS: Flexdrum.app for the host architecture only, in dist/dev/ (dev profile; `just dev-build --release`).
[group('platform')]
dev-build *args:
    tools/dev-build.sh "$@"

# macOS: build dist/dev/Flexdrum.app and run it, log in the terminal. `just dev-run -- --simulator`
[group('platform')]
dev-run *args:
    tools/dev-run.sh "$@"

# macOS: wrap a flexdrum binary in an app bundle. `just make-app dist/Flexdrum.app dist/flexdrum`
[group('platform')]
make-app app bin *targets:
    tools/make-app.sh "$@"

# macOS: build the Quick Look extensions into an app bundle (docs/quicklook.md).
[group('platform')]
quicklook app *targets:
    tools/build-quicklook.sh "$@"

# macOS: ask Quick Look for a synthetic 3F's thumbnail, as Finder does.
[group('platform')]
test-quicklook *out:
    tools/test-quicklook.sh "$@"

# macOS: fail if a binary slice needs a newer macOS. `just check-macos-min dist/flexctl x86_64 10.13`
[group('platform')]
check-macos-min binary arch max:
    tools/check-macos-min.sh "$@"

# macOS: print what ImageIO reads from exported files (EXIF, TIFF, GPS, IPTC, XMP).
[group('platform')]
image-metadata +files:
    swift tools/imageio-metadata.swift "$@"

# Linux: install the Debian/Ubuntu packages Flexdrum builds against (uses sudo).
[group('platform')]
linux-deps:
    tools/release/linux-deps.sh

# Linux, a build from source: install the desktop entry and icon. Arg: release, or a path.
[group('platform')]
desktop-entry *build:
    tools/linux-desktop-entry.sh "$@"

# ---------------------------------------------------------------------------------------------
# Release (docs/releasing.md; the release workflow normally runs these)

# Print the CHANGELOG.md section for a version (default: the workspace version).
[group('release')]
notes *version:
    #!/bin/sh
    set -eu
    v=${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}
    tools/release/notes.sh "$v"

# Build the release for this OS: release-macos, release-linux or release-windows (x64).
[group('release')]
release:
    #!/bin/sh
    set -eu
    case "{{ os() }}" in
        macos) exec tools/release/macos.sh ;;
        linux) exec tools/release/linux.sh ;;
        windows) exec pwsh -NoProfile -File tools/release/windows.ps1 -Arch x64 ;;
        *) echo "no release build for {{ os() }}" >&2; exit 1 ;;
    esac

# Build the macOS release: universal app, signed and notarised when set up, in dist/.
[group('release')]
release-macos:
    tools/release/macos.sh

# Build one architecture of the macOS release into dist/slices/.
[group('release')]
release-macos-slice target:
    tools/release/macos-slice.sh "$1"

# Build the Linux release (AppImage, .deb, flexctl zip) for this machine's architecture.
[group('release')]
release-linux:
    tools/release/linux.sh

# Build the Windows release for one architecture: x64 or arm64.
[group('release')]
release-windows arch='x64':
    pwsh -NoProfile -File tools/release/windows.ps1 -Arch "$1"

# Write the Homebrew casks for a published release. `just homebrew 0.2.0 dist/SHA256SUMS tap`
[group('release')]
homebrew version sums out:
    tools/release/homebrew.sh "$@"

# Check the Homebrew cask templates with brew style and brew info.
[group('release')]
check-homebrew:
    tools/release/check-homebrew.sh

# Download the pinned Sparkle release and print its folder.
[group('release')]
sparkle:
    tools/release/fetch-sparkle.sh

# ---------------------------------------------------------------------------------------------
# Reverse engineering (tools/re; FlexColor's files stay local and git-ignored)

# Unpack the FlexColor installer into vendor/ and the i386 slice into re/.
[group('re')]
re-extract *mpkg:
    tools/re/extract.sh "$@"

# Decompile the i386 slice with headless Ghidra into re/decomp/ (30 to 60 minutes).
[group('re')]
re-decompile:
    tools/re/decompile.sh

# Unpack the FlexColor 4.0.3 Windows installer into vendor/win403 (the last version for SCSI scanners).
[group('re')]
re-extract-win403 *dir:
    tools/re/extract-win403.sh "$@"

# Decompile FlexColor 4.0.3 with headless Ghidra into re/win403/decomp/.
[group('re')]
re-decompile-win403:
    tools/re/decompile-win403.sh

# Windows: build scsiscan-trace, which logs another program's SCSI commands.
[group('re')]
scsiscan-trace:
    cargo build --release --manifest-path tools/re/scsiscan-trace/Cargo.toml
