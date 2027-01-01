# Build and test Flexdrum

For people who want to change Flexdrum or build it from source. To only use it, get a finished
download from the [releases page](https://github.com/narrowstacks/flexdrum/releases/latest).

## Building

Requirements: Rust (the version is pinned in `rust-toolchain.toml` and installed by `rustup`
automatically), plus CMake and libclang on every system: JPEG XL export builds libjxl with
CMake and generates its bindings with bindgen, which loads libclang.

- macOS: the Xcode command line tools (they include libclang) and CMake (`brew install cmake`).
- Windows: the Visual Studio Build Tools with the "Desktop development with C++" workload (MSVC
  and the Windows SDK), CMake and LLVM. The workload includes a CMake, but it is on `PATH` only in
  the "Developer PowerShell for VS"; in a plain terminal, install CMake (`winget install
  Kitware.CMake`) or add `...\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin` under the
  Build Tools folder to `PATH`. For libclang, `winget install LLVM.LLVM`; bindgen finds it in
  `C:\Program Files\LLVM`, or set `LIBCLANG_PATH` to the folder that holds `libclang.dll`.
- Linux: the packages in `tools/release/linux-deps.sh` (Debian and Ubuntu names, `cmake` and
  `clang` among them; `just linux-deps` installs them).

Without CMake the build stops in `jxl-sys` with "is `cmake` not installed?"; without libclang,
with "Unable to find libclang". GitHub's macOS, Windows and Ubuntu runner images already have
both, so CI installs only the Linux packages. A build from source has no desktop entry, so the
desktop shows a generic icon for its window until you run `just desktop-entry` once.

The everyday commands are recipes in the `justfile`, for [just](https://github.com/casey/just)
(`brew install just`, `cargo install just` or `winget install Casey.Just`). `just` lists them
by group; each one runs a plain `cargo` command or a script in `tools/`, so you can also run
those directly.

```sh
just sim                         # the app, connected to the built-in 848 simulator
just flexctl --help              # the command line tool, see docs/cli.md
just flexctl scan --sim -o scan.fff   # a scan from the simulator
```

Flexdrum runs one copy per config folder: a second launch hands its files to the running copy
and exits. Pass `--new-instance`, or set `FLEXDRUM_CONFIG_DIR` to another folder, to run a
second copy.

On macOS, to test the app as a bundle (Info.plist, icon, Quick Look extensions) for the host
architecture only, without the universal build: `just dev-build` writes `dist/dev/Flexdrum.app`,
and `just dev-run` builds it and runs it with its log in the terminal. Both use the dev profile; add `--release` for an
optimised build. Pass app arguments after `--`:

```sh
just dev-run -- --simulator
just dev-run --release -- --simulator
```

Universal macOS build (arm64 + x86_64), checked with `lipo`, wrapped as `dist/Flexdrum.app`:

```sh
just universal
```

The app needs macOS 11 or newer. The `flexctl` x86_64 slice is built for macOS 10.13, so
`flexctl serve` (the network scanning host) runs on FireWire-era Intel Macs back to High Sierra;
`tools/check-macos-min.sh` (`just check-macos-min`) fails the build if that slice asks for anything newer.

The app bundle includes Quick Look extensions (3F thumbnails and previews in Finder); see
[Quick Look](quicklook.md), including what signing other Macs need.

## Testing

```sh
just check      # no em dashes, cargo fmt --check, clippy with warnings as errors, UI text checks
just test       # unit tests (cargo test --workspace); `just test -p CRATE [FILTER]` for one crate
just ui-test    # scripted UI tests (tools/ui-test.sh)
```

All of them must pass before a change lands; clippy warnings and fmt diffs are treated as
failures.

The UI tests run against the real app window offscreen, so they work headless or with the screen
locked. Scripts are in `tests/ui/`, and the commands they use are documented in
`crates/flexdrum/src/bin/flexdrum-uitest.rs`.
