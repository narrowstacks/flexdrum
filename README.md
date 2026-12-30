# Flexdrum

Open software for Hasselblad Flextight scanners.

Flexdrum is a modern replacement for FlexColor, the scanning software that shipped with
Imacon and Hasselblad Flextight film scanners. It is written in Rust with the GPUI toolkit and
runs natively on macOS (Apple silicon and Intel), Windows (x64 and ARM64) and Linux (x86_64 and
aarch64).

The first release, v0.1.0, came out on 2026-12-14. Download it from the
[releases page](https://github.com/narrowstacks/flexdrum/releases/latest) or see
[Installing](#installing). User guides are at
[flexdrum.narrowstacks.dev/docs](https://flexdrum.narrowstacks.dev/docs/) and in the app's Help
panel.

> **Status: early.** The driver scans with a real Flextight 848 over FireWire on Windows, on Linux
> (Ubuntu) and on a Big Sur era iMac (previews, final scans, holder reading, autofocus and the
> detail view). Local FireWire scanning on macOS 26 and later has not run on a scanner yet
> ([#520](https://github.com/narrowstacks/flexdrum/issues/520)); on those Macs, scan over the
> network from a host that can reach the scanner. Flexdrum also scans with a real Flextight Photo
> over SCSI on Linux. The other models are untested, and parts of the app have only run against the
> built-in simulators. See
> [hardware bring-up](docs/roadmap/hardware-bring-up-848.md).

## Features

- **Scanning:** preview, then batch-scan one or many crops per holder from a job queue with a
  persistent log, retries and notifications. Rows fill in on screen as they arrive. The app
  reads the holder's code strip, supports custom holder profiles, finds the frames on a preview
  (with deskew) and reads 35 mm DX edge codes. Resolution comes from the scanner's real optical
  steps, with optional lens zoom to the crop. An autofocus sweep for final scans (off by
  default), a focus check, and a detail view that scans a small area at final dpi in place.
- **Film conversion:** positive, color negative, B&W negative and B&W positive. FlexColor's own
  classic engine (it reproduces FlexColor's previews, and every FlexColor preset loads), and the
  newer Print and Flat engines for negatives and slides: film base from the rebate, one fit for
  a whole roll, white balance, faded-dye restoration, and a fit to a lab scan of the same frame.
  B&W film exports as true single-channel gray.
- **Editing:** crops with aspect presets and numeric entry, per-crop rotation and mirroring,
  fine rotation, levels, per-channel curves, midtone and the black, white and gray pickers,
  unsharp mask, dust and scratch removal with an editable mask, named setups, and copy or paste
  settings across a filmstrip. Undo and redo for all of it.
- **Viewing:** zoom and pan with full-resolution tiles, a color-managed viewer, a before/after
  split, histograms, shadow and highlight clipping overlays, a densitometer and a focus map.
- **Files:**
  - 3F raw files in two flavors: **FlexColor-compatible** (strict, so FlexColor 4.8 still opens
    them) and **Flexdrum** (the full 14-bit scan, lossless, with Flexdrum's metadata; BigTIFF
    past 4 GiB).
  - Exports as TIFF, JPEG, PNG, WebP, AVIF and linear DNG, in sRGB, Adobe RGB, ProPhoto, P3 or
    gray with embedded profiles, resized and sharpened, each checked on disk after writing. Also
    3D LUTs (`.cube`) of a develop, and contact sheets as PDF or JPEG.
  - File names from templates and presets, roll and frame metadata written to EXIF, XMP and
    IPTC, and optional round-trip editing (reopen an export with the setting that made it).
  - A per-unit input profile built from a scan of an IT8 target.
- **Library:** rolls and scans in SQLite with search, filters, ratings, edit history, snapshots
  and virtual copies. It finds moved files by content hash, re-checks files for damage, reports
  a roll's exposure frame by frame, and keeps scanner usage and calibration statistics.
- **Network scanning:** the scanner on one machine (`flexctl serve`, which also runs on
  FireWire-era Intel Macs back to macOS 10.13), the app on another, found on the LAN and paired
  by a short code.
- **Interface:** a native menu bar on macOS (and a menu bar above the toolbar on Windows and
  Linux), customizable keyboard shortcuts, themes with a choice of
  brightness, accent color and text size, a performance profile for older computers, and, on
  macOS, Finder thumbnails and Quick Look previews for 3F files.
- **Command line:** `flexctl` scans, converts and inspects files, analyzes scans, and manages
  rolls and the library. See [docs/cli.md](docs/cli.md) and
  [scripting examples](docs/cli-examples.md).
- **Libraries:** other programs can drive a scanner through the `flextight` crate's stable
  `flextight::api` module (Rust), or its Python bindings, which return scans as numpy arrays,
  locally or through a scanner host. See [crates/flextight-py](crates/flextight-py/README.md).
  The crates are on crates.io (`flextight`, `flextight-remote`, `flextight-transport`,
  `flexdrum-pool`, `fff-format`), and the Python wheel is on PyPI as a pre-release
  (`pip install --pre flextight`).

[docs/flexcolor-feature-parity.md](docs/flexcolor-feature-parity.md) compares every FlexColor
feature with Flexdrum's, and [docs/roadmap/ROADMAP.md](docs/roadmap/ROADMAP.md) lists what is
planned.

## Supported scanners

The Flextight 848 is the first target, tested on Windows, on Linux and on macOS 11 (Big Sur). The
Flextight Photo is tested on Linux, over SCSI: with `flexctl` in the 36x24 and 60x60 frames, and with
a preview and a scan in the app. The 343,
646, 949, 2848, X1 and X5, and the Precision and Progression families, scan film in their simulators
only: nobody has tried Flexdrum with the real scanners. The RF cannot scan yet.

On macOS 26 and later, FireWire scanners are reached through the ASFireWire driver's SCSI task
interface. That path is not tested on a scanner yet
([#520](https://github.com/narrowstacks/flexdrum/issues/520)). On Linux the scanner appears as a
SCSI generic device through `firewire-sbp2`; the `.deb` gives the logged-in
user access, and other installs need [one command](docs/cli.md#scanner-or-simulator) for it (the Homebrew
`flexctl` cask prints it). On Windows the scanner must be bound to the `scsiscan` still-image driver with
Hasselblad's INF.

## Firmware

The scanner needs firmware that is loaded from the host every time it powers on. Flexdrum does
not include that firmware, because Hasselblad owns it. You supply it from your own copy of
FlexColor, downloaded from Hasselblad. The 848 firmware in the Mac and Windows downloads is
identical, so either one works. The app asks for the download on first run (or later in
Settings), checks it and keeps a copy; on the command line, `flexctl firmware import <download>`
does the same.

Flexdrum never writes to scanner flash.

## Installing

Downloads are on the [releases page](https://github.com/narrowstacks/flexdrum/releases/latest):
a DMG for macOS 11 and later, an installer for Windows 10 and 11 (x64 and
ARM64), and an AppImage and `.deb` for Linux (x86_64 and aarch64). The macOS and Windows builds are
signed, and the app updates itself. Install steps for each system are in the
[guides](https://flexdrum.narrowstacks.dev/docs/).

With Homebrew on macOS or Linux (on Linux, Homebrew 6.0 or later installs the AppImage):

```sh
brew install --cask narrowstacks/flexdrum/flexdrum
```

Only the command line tool, `flexctl`, on macOS 10.13 and later or on Linux (x86_64 and aarch64,
glibc 2.35 or later):

```sh
curl -fsSL https://github.com/narrowstacks/flexdrum/releases/latest/download/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://github.com/narrowstacks/flexdrum/releases/latest/download/install.ps1 | iex
```

`flexctl self-update` keeps that copy current; see
[docs/cli.md](docs/cli.md#installing-and-updating).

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
[docs/quicklook.md](docs/quicklook.md), including what signing other Macs need.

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

## Layout

Each crate has its own README.

| Crate | What | License |
|---|---|---|
| [`flexdrum`](crates/flexdrum/README.md) | The GPUI desktop app and its offscreen UI test harness | GPL |
| [`flexctl`](crates/flexctl/README.md) | The command line tool and scanner host ([docs](docs/cli.md)) | GPL |
| [`flexdrum-imaging`](crates/flexdrum-imaging/README.md) | Correction engines, developing and saving scan documents, color management, exports | GPL |
| [`flexdrum-library`](crates/flexdrum-library/README.md) | The scan library in SQLite, the one export path, fixity and statistics | GPL |
| [`flexdrum-session`](crates/flexdrum-session/README.md) | The scanner session worker and the network scanner host | GPL |
| [`flexdrum-acquisition`](crates/flexdrum-acquisition/README.md) | Turns a finished acquisition into a scan document; shared by the app and `flexctl` | GPL |
| [`flexdrum-quicklook`](crates/flexdrum-quicklook/README.md) | Finder thumbnails and Quick Look previews for 3F files | GPL |
| [`flextight`](crates/flextight/README.md) | Scanner driver: models, frames and holders, calibration, focus, firmware, scan planning, simulator | MIT |
| [`flextight-transport`](crates/flextight-transport/README.md) | SCSI transport per OS (macOS SCSITask, Linux SG_IO, Windows scsiscan) | MIT |
| [`flextight-remote`](crates/flextight-remote/README.md) | Network scanning client: protocol, connection, LAN discovery, pairing | MIT |
| [`flextight-py`](crates/flextight-py/README.md) | Python bindings for the driver, local and through a scanner host | MIT |
| [`fff-format`](crates/fff-format/README.md) | 3F files: TIFF/BigTIFF I/O, the 3F container, FlexColor settings | MIT |
| [`flexdrum-pool`](crates/flexdrum-pool/README.md) | The one bounded worker pool every image kernel runs on | MIT |

| Folder | What |
|---|---|
| `docs/re` | Notes on how FlexColor and the scanners work, from reverse engineering for interoperability |
| `docs/roadmap` | Planned work, one file per item, indexed in [ROADMAP.md](docs/roadmap/ROADMAP.md) |
| `docs/hardware` | Hardware bring-up session plans |
| `docs/perf`, `docs/research` | Performance measurements and research notes |
| `docs/help` | The user guides: the app's Help panel and the website's `/docs` read these files |
| `examples/scripts` | Shell and Python scripts that use `flexctl` ([guide](docs/cli-examples.md)) |
| `tests/ui` | Scripts for the offscreen UI tests |
| `tools` | Build, test and release scripts (run through the `justfile`); `tools/re` holds the local reverse-engineering tools |

The original FlexColor installers and anything extracted from them stay local in git-ignored
folders (`vendor/`, `re/`). They are never committed.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for how to propose a change and send pull requests.

## License

The Flexdrum app and its image, library and command-line crates are licensed under the GNU
General Public License, version 3 or later: see [LICENSE](LICENSE).

The scanner and file format crates are MIT licensed so other tools can reuse them: `flextight`
(Flextight protocol, calibration, firmware import), its Python bindings (`flextight-py`),
`flextight-transport` (SCSI and FireWire transports), `flextight-remote` (the network scanning
client: protocol, connection, discovery, pairing) and `fff-format` (reading and writing
FlexColor 3F files: TIFF/BigTIFF, previews, FlexColor settings), with the worker pool it uses
(`flexdrum-pool`). See [LICENSE-MIT](LICENSE-MIT) and the `LICENSE` file in each crate.

## Trademarks

Hasselblad, Imacon, Flextight and FlexColor are trademarks of their respective owners. Flexdrum is
an independent project. It is not affiliated with, made by or endorsed by Hasselblad. The names
are used only to say which scanners and files Flexdrum works with.
