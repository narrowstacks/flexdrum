# Flexdrum

Open software for Hasselblad Flextight scanners.

Flexdrum is a modern replacement for FlexColor, the scanning software that shipped with
Imacon and Hasselblad Flextight film scanners. It is written in Rust with the GPUI toolkit.
It runs natively on current Macs, both Apple silicon and Intel, and is built so that Windows and
Linux versions can follow.

> **Status: early.** Development so far has used a built-in Flextight 848 simulator. The driver
> has not been run against a real scanner yet, so treat everything hardware-related as
> unverified.

## Features

- **Scanning:** preview, then batch-scan one or many crops per holder, with a job queue. The app
  detects the holder automatically and supports custom holder profiles. Resolution is chosen from
  the scanner's real optical steps, with optional lens zoom to crop.
- **Film conversion:** positive, color negative, B&W negative and B&W positive. Choose the
  classic FlexColor-compatible engine or the newer Print and Flat engines. B&W film exports as
  true single-channel gray TIFF (8 or 16 bit).
- **Editing:** crops with aspect presets, rotate and mirror, undo and redo, and copy or paste
  settings across a filmstrip with multi-select.
- **Viewing:** zoom and pan, a before/after split, an RGB histogram (luminance for B&W), and separate shadow and
  highlight clipping overlays.
- **Files:** 3F raw files in two variants:
  - **FlexColor-compatible:** strict, so FlexColor 4.8 on older hardware can still open them.
  - **Flexdrum:** keeps the full 14-bit scan and extra metadata.

  Also uncompressed TIFF export, and file names built from templates.
- **Interface:** a native macOS menu bar, keyboard shortcuts, and themes with a choice of
  brightness, accent color and text size.
- **Command line:** `flexctl` lists devices, plans, scans, inspects and converts files, and
  manages rolls and the library. See [docs/cli.md](docs/cli.md) and
  [scripting examples](docs/cli-examples.md).
- **Libraries:** other programs can drive a scanner through the `flextight` crate's stable
  `flextight::api` module (Rust), or its Python bindings, which return scans as numpy arrays.
  See [crates/flextight-py](crates/flextight-py/README.md).

See [docs/roadmap/ROADMAP.md](docs/roadmap/ROADMAP.md) for what is planned: hardware bring-up,
automatic frame detection, roll metadata and a library, more export formats, and Windows and
Linux support.

## Supported scanners

The Flextight 848 is the first target. The driver already recognizes the other models (343, 646,
949, X1, X5), but supporting them needs testing on real hardware and, for some, different
firmware files.

On macOS 26 and later, FireWire scanners are reached through the ASFireWire driver's SCSI task
interface.

## Firmware

The scanner needs firmware that is loaded from the host every time it powers on. Flexdrum does
not include that firmware, because Hasselblad owns it. You supply it from your own copy of
FlexColor, downloaded from Hasselblad. The 848 firmware in the Mac and Windows downloads is
identical, so either one works. A guided import is on the roadmap
([firmware-import-onboarding](docs/roadmap/firmware-import-onboarding.md)).

Flexdrum never writes to scanner flash.

## Building

Requirements: Rust (the version is pinned in `rust-toolchain.toml` and installed by `rustup`
automatically), on macOS the Xcode command line tools, and on Windows the Visual Studio Build
Tools with the "Desktop development with C++" workload (MSVC and the Windows SDK).

```sh
cargo run -p flexdrum -- --simulator    # the app, connected to the built-in 848 simulator
cargo run -p flexctl -- --help          # the command line tool, see docs/cli.md
```

Universal macOS build (arm64 + x86_64), checked with `lipo`, wrapped as `dist/Flexdrum.app`:

```sh
tools/build-universal.sh
```

The app needs macOS 11 or newer. The `flexctl` x86_64 slice is built for macOS 10.13, so
`flexctl serve` (the network scanning host) runs on FireWire-era Intel Macs back to High Sierra;
`tools/check-macos-min.sh` fails the build if that slice asks for anything newer.

The app bundle includes Quick Look extensions (3F thumbnails and previews in Finder); see
[docs/quicklook.md](docs/quicklook.md), including what signing other Macs need.

## Testing

```sh
cargo test --workspace      # unit tests
tools/ui-test.sh            # scripted UI tests
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
```

All four must pass before a change lands; clippy warnings and fmt diffs are treated as failures.

The UI tests run against the real app window offscreen, so they work headless or with the screen
locked. Scripts are in `tests/ui/`, and the commands they use are documented in
`crates/flexdrum/src/bin/flexdrum-uitest.rs`.

## Layout

| Path | What |
|---|---|
| `crates/flexdrum` | The GPUI desktop app |
| `crates/flexdrum-imaging` | Correction engines, developing and saving scan documents, exports |
| `crates/fff-format` | 3F files (MIT): TIFF/BigTIFF I/O, the 3F container, FlexColor settings |
| `crates/flexdrum-pool` | The one bounded worker pool every image kernel runs on (MIT), with background priority |
| `crates/flextight` | Scanner driver: models, frames and holders, calibration, scan planning, simulator |
| `crates/flextight-transport` | SCSI transport per OS (macOS SCSITask, Linux SG_IO, Windows scsiscan) |
| `crates/flexctl` | Command line tool ([docs](docs/cli.md)) |
| `crates/flextight-remote` | Network scanning client (MIT): the protocol, the connection to a scanner host, LAN discovery, pairing |
| `crates/flexdrum-session` | The scanner session worker and the scanner host (`flexctl serve`) |
| `crates/flextight-py` | Python bindings for the scanner driver, local and through a scanner host (MIT, [docs](crates/flextight-py/README.md)) |
| `docs/re` | Notes on how FlexColor and the scanners work, from reverse engineering for interoperability |
| `docs/roadmap` | Planned work, one file per item |
| `examples/scripts` | Shell and Python scripts that use `flexctl` ([guide](docs/cli-examples.md)) |
| `tools` | Build, test and local analysis scripts |

The original FlexColor installers and anything extracted from them stay local in git-ignored
folders (`vendor/`, `re/`). They are never committed.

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
