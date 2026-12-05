# Black-and-white film

Status: done (follow-ups listed) | Size: S | Group: Image processing and color
Depends on: nothing; gray ICC profiles depend on icc-color-management

Implemented (2026-12-05): B&W negative and B&W positive develop to true gray in every engine,
export as single-channel TIFF, and show as gray in the app.

## Goal

Scan B&W film the way FlexColor does (scan RGB, convert to gray), and get gray files out:
one sample per pixel, at 8 or 16 bit, for both negatives and slides, with a choice of how gray
is made in the modern engines.

## Background

- The 848 is trilinear: FlexColor always scans RGB and converts in the output line handler. SCSI
  scan modes are unchanged.
- Output Mode (`docs/re/image-pipeline.md` §I.6): 2 Gray 8 (`CGrayLineHandler`, `v >> 6`, truncating),
  5 Gray 16 (`CGray16LineHandler`, `v << 2`), 3 line art. Gray is `RGBToGray` 0x2a2a34:
  `trunc(0.2125 R + 0.7154 G + 0.0721 B)`, clamped to 16383 (**confirmed**).
- TIFF layout of Gray 8 / Gray 16: 1 sample, Photometric 1 (BlackIsZero)
  (`docs/re/3f-format.md` §4.2).
- FilmType is 0 positive, 1 color negative, 2 B&W negative. FlexColor has no B&W positive type; the
  13 shipped B&W presets are all FilmType 2 with Mode 2. A B&W slide in FlexColor is a positive
  with a gray Mode.

## What was done

- Before: B&W negative existed as a film. The classic engine went gray on Modes 2/3/5, the modern
  engines on FilmType 2. Gray renders were three equal channels; TIFF export already wrote one
  sample per pixel. There was no B&W positive and no channel choice, the histogram was RGB and
  color sliders stayed visible.
- `develop::Film::BwPositive`, stored as FilmType 0 + Mode 2 (`ImageCorrection::bw_positive`), so
  existing FilmType values keep their meaning and FlexColor reads it as a gray positive.
  Positives, color or B&W, use the classic engine only.
- Gray output follows the Mode in both engines (`ImageCorrection::is_gray`).
- Gray mix (`develop::GrayMix`: luminance, red, green, blue) for Print and Flat, in Flexdrum's own
  `FlexdrumGrayMix` setting key. The strict FlexColor save drops it, like `FlexdrumEngine`.
- flexctl: `--film bw-positive` (`bw` keeps meaning B&W negative, alias `bw-negative`) and
  `--gray-mix`; `inspect` prints the film and the gray mix.
- App: B&W positive in the Image menu, the Film panel, Settings (default film) and Cmd 4. Gray
  documents get a one-channel luminance histogram, no saturation (classic) or color balance
  (Print/Flat) sliders, and a Gray from control for Print/Flat. Auto keeps the chosen mix.
  Clipping overlays work on gray unchanged (the three channels are equal).
- Tests: `RGBToGray` values and clamping, gray mix per channel, 8/16-bit gray TIFF (1 sample,
  Photometric 1, Gray 8 truncation), B&W positive round trip through settings and both 3F flavors,
  existing FilmType values, gray histogram and clipping, and `tests/ui/black-and-white.txt`.

## Follow-ups

- Gray ICC: FlexColor embeds a synthesized gray profile for unconverted gray (§II.5.4, a fitted
  single-gamma GRAY profile). Flexdrum's exports are untagged today; add it with
  `icc-color-management.md`.
- Gray 16 encoding: Flexdrum's 16-bit exports (RGB and gray) widen with `v << 2 | v >> 12` for
  full range; FlexColor's Gray 16 and RGB 16 write `v << 2`. Decide whether strict exports should
  match.
- Export bit depth is chosen at export time; the setting's Mode (2 or 5) is not updated to match.
  FlexColor would store Mode 5 for a 16-bit gray output.
- Line art (Mode 3) develops as gray, not as a 1-bit threshold image.
- Gray mix for the classic engine (FlexColor only has luminance); a channel mixer with weights.
- Viewer: the clipping overlay shows red/blue for gray too; a neutral overlay could suit gray.

## How to test

- `cargo test -p flexdrum-imaging` (develop, document, color, settings tests).
- `flexctl scan --sim --film bw-positive --tiff out.tif --bits 8 --output out.fff`, then
  `sips -g samplesPerPixel -g space out.tif` shows 1 sample, Gray.
- `tools/ui-test.sh tests/ui/black-and-white.txt`.
