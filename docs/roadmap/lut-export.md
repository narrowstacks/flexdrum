# Export a look as a 3D LUT

Status: done-partly (manual check in Resolve and darktable open) | Size: M | Group: Files and formats
Depends on: modern-negative-engines, dng-output or flat-positive-output (a defined input encoding)

Implemented (2026-12-06): File > Export Look as LUT... in the app (and a button in the Negative
section, "Export roll look as LUT..." on a roll) writes the selected scan's develop as a 65-point
`.cube` and, beside it, the scan's **log TIFF**, the LUT's declared input. `flexctl scan|convert
--lut FILE.cube [--lut-size N] --log FILE.tif` does the same from the command line. Code:
`crates/flexdrum-imaging/src/lut.rs`.

## What was done

- **Input encoding**: the log TIFF, a 16-bit RGB TIFF of the uncorrected scan, untagged and
  oriented like exports, each linear 14-bit sample v stored as `x = ln(v) / ln(16383)` (0 read as
  1). Every stored sample decodes back to its 14-bit value within 2e-4.
- **Output**: the export's color management (Settings > Output's color space or gray space;
  `--output-space`, `--gray-output`), encoded with that space's tone curve, 0..1. Gray documents
  give R = G = B.
- **Sampling**: the grid goes through the same engine and ICC conversion as an export
  (`develop::look_engine`: the engine with the classic unsharp mask and color noise filter off),
  so at grid points the LUT is Flexdrum's render. Classic, Print and Flat settings all work;
  positives too (File menu; they have no Negative section).
- **File**: standard `.cube`: comment header (input encoding, output profile, engine and its
  parameters, roll or frame look, the stages left out, grid), `TITLE`, `LUT_3D_SIZE`,
  `DOMAIN_MIN 0 0 0`, `DOMAIN_MAX 1 1 1`, red fastest.
- **Left out, and said so in the header and the Negative section**: sharpening, color noise
  filter, dust and scratch repair, grain filter, straightening, turns and mirroring.
- **Check**: every export compares the LUT (tetrahedral) on the scan's log encoding with
  Flexdrum's render of the same scan, downscaled to 1024 px, and reports CIE76 Delta E in the
  status line (`flexctl` prints it too).

### Validation (2026-12-06)

`tests/lut.rs` renders the simulator's synthetic 120 strips both ways (Flexdrum's render, and the
`.cube` read back from disk on the log encoding), 186 496 pixels each, Delta E in Lab through the
output profile. At 65 points (the default), worst of Adobe RGB and sRGB:

| scan | trilinear mean / max | tetrahedral mean / max |
|---|---|---|
| color negative, Print, roll fit | 0.12 / 0.82 | 0.10 / 0.77 |
| color negative, Print, exposure +0.7, balance, contrast 1.6 | 0.19 / 0.68 | 0.16 / 0.66 |
| color negative, Flat | 0.04 / 0.77 | 0.03 / 0.66 |
| slide, Classic (auto levels) | 0.04 / 0.12 | 0.04 / 0.12 |
| B&W negative, Print (gray) | 0.03 / 0.43 | 0.03 / 0.42 |

At 33 points the means stay under 1 but the max reaches 2.5 (Print) and 3.1 (Flat, at the
clip), so 65 is the default and 33 is only offered in `flexctl --lut-size`.

Independent of Flexdrum's own interpolation: ffmpeg's `lut3d` filter (tetrahedral, one of
Resolve's two interpolations) applied the exported `.cube` to the exported log TIFF and
the result was compared with Flexdrum's own 16-bit sRGB TIFF export of the scan:

- simulator 60x60 frame at 600 dpi, Print: mean 0.10, p99 0.52, max 0.86 over 4.1 M pixels;
- the owner's real color negative (`FLEXDRUM_REAL_3F`, 3200 dpi, Print engine, sRGB): mean
  0.24, p99 0.75, max 1.42 over 63 M pixels (65 points; 33 points: mean 1.1, max 3.7).

Not run: DaVinci Resolve, Photoshop, Affinity and darktable themselves (none installed).

## Decisions

- Input encoding: a log encoding of the linear scan (the log TIFF), not the linear TIFF, the
  Flat export or a DNG. Linear values put a negative's densest third between the first two grid
  points; a standard `.cube` has no shaper (Resolve's `LUT_1D_SIZE` pre-LUT is a dialect other
  apps reject); the Flat export would leave the inversion out of the LUT (only the print curve
  would be left); a DNG goes through the raw editor's own matrix and tone, so its values are not
  defined.
- `ln(v) / ln(16383)` puts 1 and 16383 at the ends with no free parameter, so every scan (and
  roll) shares one encoding.
- Grid 65 by default: 33 misses the tolerance on Print and Flat curves near the clip.
- Output space: the export's own setting, so the LUT reproduces the export; no separate
  Rec.709 (video) choice yet (it shares sRGB's primaries; a follow-up).
- UI: a separate action (File menu, Negative section button), not an export format: a LUT is
  not an image of the scan, and the log TIFF it needs is written with it.
- Lightroom: not covered. It needs a Camera Raw profile (`.xmp` with an embedded LUT) built in
  Camera Raw from a `.cube`; Adobe documents that format only through Camera Raw.
- A LUT is one frame's or one roll's look: the header says which, and a roll look applies to the
  roll's frames that follow the roll fit with the same adjustments.

## Follow-ups

- Rec.709 / gamma 2.4 output for video, and ACES or other scene-referred outputs.
- Lightroom profile (`.xmp`) export, or written steps for making one in Camera Raw.
- Log TIFF export for a whole roll at once (today: export from each frame, or `flexctl --log`).
- Creative LUTs on slides, the FlexColor engine and gray pictures (see below).
- Tell LUTs for log input apart, or let the user name the input space.
- Check in Resolve, Photoshop, Affinity and darktable (the acceptance criterion's manual half).

## A `.cube` as a creative look (2026-12-25)

The Develop tab's LUT section puts a `.cube` over a picture, with a strength. Code:
`crates/flexdrum-imaging/src/cube_look.rs`.

- **Where**: last in `develop::render_engine`, after noise reduction and sharpening, so those do the
  same with and without it. The view, tiles, live view, exports and Export Look as LUT all use it.
- **Input**: sRGB, which is what Print and Flat develop color negatives to. Slides and the FlexColor
  engine develop to the scanner's RGB, so a LUT there needs the scanner's profile in the engine
  first; they have no LUT section for now. Gray exports hold one channel.
- **Storage**: the setting (`FlexdrumLut`) has the name, the start of the file's SHA-256 and the
  strength. The file is copied to `LUTs` in the config folder. A 65-point table is megabytes, too
  much for each setting and history step.
- **Missing file**: the picture shows without the LUT and the section says so; exports stop with an
  error, so nobody gets files without the look by accident.
- It moves with the Color group of Paste some, setups keep it, and Reset takes it off.

## Goal

Save the color and tone part of a develop (a negative inversion, a roll fit, or a positive's
corrections) as a `.cube` 3D LUT, so the same conversion can be applied in DaVinci Resolve,
Photoshop, Affinity, darktable or Lightroom (as a profile) to Flexdrum's linear exports.

## Background

- The Print and Flat engines are per-pixel functions of linear scanner RGB plus spatial steps
  elsewhere in the pipeline (dust repair, sharpening, rotation) (`crates/flexdrum-imaging/src/develop.rs`,
  `negative.rs`, `pipeline.rs`). Only the per-pixel part fits in a LUT.
- `NegativeParams` (film base, Dmin, Dmax, exposure, balance, crosstalk) fully describes the
  modern engines' color math, and a roll fit shares one set across a roll (`roll.rs`).
- Flexdrum already exports linear DNG and a flat positive, which are the natural LUT inputs.

## Implementation ideas

- Define the LUT's input encoding explicitly and export a matching file: either the scan's linear
  16-bit TIFF (input = linear scanner RGB, so the LUT needs a 1D shaper; `.cube` supports a 1D
  pre-LUT via `LUT_1D_SIZE` in Resolve's dialect) or a log encoding of it, chosen in the dialog.
- Sample the develop's per-pixel function on a 33 or 65 point grid in the input encoding; output
  in the chosen output space (sRGB, Display P3, Rec.709 for video).
- Export > Look as LUT from the Negative section; "Roll look" when the frame has a roll fit.
- Write `TITLE`, `DOMAIN_MIN/MAX` and a comment header naming the input encoding, the engine and
  the params, so the user knows which files it applies to.
- Also the reverse, later: import a `.cube` as a creative look applied after the engine.

## Open questions and risks

- Lightroom cannot apply a `.cube` directly; it needs a profile (`.xmp` with an embedded LUT) made
  in Camera Raw. Document the steps or write that format if it is open enough.
- Out-of-range values: negatives have a density range that a 33-point grid samples coarsely near
  the base; use the shaper to spend grid points where the data is.
- A LUT bakes one frame or roll; per-frame fits differ, so explain it is a roll look.

## How to test

- Unit: apply the exported LUT with trilinear and tetrahedral interpolation to a simulator scan in
  the declared input encoding; compare to Flexdrum's own render (mean dE under 1, max under 3,
  spatial steps off).
- Manual: load in Resolve and darktable on the exported linear TIFF.

## Acceptance criteria

- The same frame looks the same in Flexdrum and in Resolve with the exported LUT on the exported
  input file, within the unit-test tolerance.
