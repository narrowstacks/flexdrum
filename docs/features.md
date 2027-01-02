# Features in detail

The full list of what Flexdrum does. The [README](../README.md) has the short version, and the
[guides](https://flexdrum.narrowstacks.dev/docs/) explain how to use it.

- **Three modes:** Scan for the holder, the preview and the scan settings, Library for all your scans,
  and Edit to develop a picture. Scans continue while you work in Library or Edit.
- **Scanning:** preview, then batch-scan one or many crops per holder from a job queue with a
  persistent log, retries and notifications. Rows fill in on screen as they arrive. The app
  reads the holder's code strip, supports custom holder profiles, finds the frames on a preview
  (with deskew) and reads 35 mm DX edge codes. Resolution comes from the scanner's real optical
  steps, with optional lens zoom to the crop. An autofocus sweep for final scans,
  a focus check, and a detail view that scans a small area at final dpi in place.
- **Film conversion:** positive, color negative, B&W negative and B&W positive. FlexColor's own
  classic engine (it reproduces FlexColor's previews, and every FlexColor preset loads), and the
  newer Print and Flat engines for negatives and slides: film base from the rebate, one fit for
  a whole roll, white balance, faded-dye restoration, and a fit to a lab scan of the same frame. In
  Print and Flat, a `.cube` LUT can add its look to color negatives. B&W film exports as true single-channel gray.
- **Editing:** crops with aspect presets and numeric entry, also on a finished scan (the file keeps
  the full scan), per-crop rotation and mirroring, fine rotation, levels, per-channel curves, midtone
  and the black, white and gray pickers, noise reduction, unsharp mask, dust and scratch removal with
  an editable mask, named setups, and copy or paste settings across a filmstrip. Undo and redo for all
  of it.
- **Optional AI tools:** a dust detector for negatives that finds hairs and lint, and automatic
  rotation that turns new scans upright. Each is a separate download, and both work on your computer.
- **Viewing:** zoom and pan with full-resolution tiles, a color-managed viewer, a before/after
  split, histograms, shadow and highlight clipping overlays, a densitometer and a focus map.
- **Files:**
  - 3F raw files in two flavors: **FlexColor-compatible** (strict, so FlexColor 4.8 still opens
    them) and **Flexdrum** (the full 14-bit scan, lossless, with Flexdrum's metadata; BigTIFF
    past 4 GiB).
  - Exports as TIFF, JPEG, JPEG XL, PNG, WebP, AVIF and linear DNG, in sRGB, Adobe RGB,
    ProPhoto, P3 or gray with embedded profiles, resized and sharpened, each checked on disk
    after writing. One export can write several files, such as a full TIFF and a web JPEG. Also 3D
    LUTs (`.cube`) of a develop, and contact sheets as PDF or JPEG.
  - File names from templates and presets, roll and frame metadata written to EXIF, XMP and
    IPTC, and optional round-trip editing (reopen an export with the setting that made it).
  - A per-unit input profile built from a scan of an IT8 target.
- **Library:** rolls and scans in SQLite with search, filters, ratings, edit history, snapshots
  and virtual copies. It finds moved files by content hash, re-checks files for damage and
  restores them from a backup folder, follows the folders that you imported, reports
  a roll's exposure frame by frame, and keeps scanner usage and calibration statistics.
- **Network scanning:** the scanner on one machine (Share this scanner in the app, or `flexctl serve`, which also runs on
  FireWire-era Intel Macs back to macOS 10.13), the app on another, found on the LAN and paired
  by a short code.
- **Interface:** a native menu bar on macOS (and a menu bar above the toolbar on Windows and
  Linux), customizable keyboard shortcuts, themes with a choice of
  brightness, accent color and text size, a performance profile for older computers, and, on
  macOS, Finder thumbnails and Quick Look previews for 3F files.
- **Command line:** `flexctl` scans, converts and inspects files, analyzes scans, and manages
  rolls and the library. See [the flexctl guide](cli.md) and
  [scripting examples](cli-examples.md).
- **Libraries:** other programs can drive a scanner through the `flextight` crate's stable
  `flextight::api` module (Rust), or its Python bindings, which return scans as numpy arrays,
  locally or through a scanner host. See [its README](../crates/flextight-py/README.md).
  The crates are on crates.io (`flextight`, `flextight-remote`, `flextight-transport`,
  `flexdrum-pool`, `fff-format`), and the Python wheel is on PyPI as a pre-release
  (`pip install --pre flextight`).

[The FlexColor comparison](flexcolor-feature-parity.md) compares every FlexColor
feature with Flexdrum's, and [the roadmap](roadmap/ROADMAP.md) lists what is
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
user access, and other installs need [one command](cli.md#scanner-or-simulator) for it (the Homebrew
`flexctl` cask prints it). On Windows the scanner needs the `scsiscan` still-image driver with Hasselblad's
INF. Flexdrum takes the INF from the FlexColor download for Windows and can add it (not on ARM64), so
you do not install FlexColor. Nobody has tested this with a scanner on a computer that never had
FlexColor.

The [hardware bring-up notes](roadmap/hardware-bring-up-848.md) say what ran on a real 848.

## Firmware

The scanner needs firmware that is loaded from the host every time it powers on. Flexdrum does
not include that firmware, because Hasselblad owns it. You supply it from your own copy of
FlexColor, downloaded from Hasselblad. The 848 firmware in the Mac and Windows downloads is
identical, so either one works. The app asks for the download on first run (or later in
Settings), checks it and keeps a copy; on the command line, `flexctl firmware import <download>`
does the same.

Flexdrum never writes to scanner flash.
