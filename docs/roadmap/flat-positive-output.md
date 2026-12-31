# Flat negative-to-positive output

Status: done (Lightroom check with the owner open) | Size: S | Group: Image processing and color
Depends on: modern-negative-engines, dng-output (optional linear DNG variant)

## Goal

A first-class export of an unclipped, low-contrast positive with all tonal information kept,
meant for grading elsewhere (Lightroom, Capture One, Photoshop).

## Background

- `NegOutput::Flat` in `crates/flexdrum-imaging/src/negative.rs` already produces normalized
  density with headroom at both ends.
- FlexColor has no equivalent: its outputs are either the gamma-2.0 raw in the 3F or fully
  corrected images, and 8-bit output truncates (`docs/re/image-pipeline.md` §I.6).

## Implementation ideas

- Export preset "Flat positive (16-bit TIFF)": Flat engine, 16-bit, embedded profile of a linear
  or gamma-1.8 wide-gamut space (ProPhoto by default), filename suffix `-flat`.
- Guarantee no clipping: verify after render that fewer than 0.01 % of pixels hit 0 or 65535 and
  log the min/max; widen headroom automatically if not.
- Optional "flat linear DNG" variant once DNG output exists, so raw editors apply their own
  curves.
- Batch: allow "Export flat positive" for every scan in the filmstrip.

## Open questions and risks

- Which gamma/primaries suit the target editors best: test in Lightroom with the owner.

## How to test

- Unit: flat render of a synthetic negative spans 2 % to 98 % of range, no clipped pixels.
- Offscreen UI: export preset produces a file whose profile tag and bit depth match.

## Acceptance criteria

- Exported flat files open in Lightroom with no clipped channel on the owner's sample roll, and a
  single auto-tone gives a usable starting point.

## Status

Done (2026-12-08, #207):

- `ExportSpec::flat` and `develop::flat_positive`: the export path renders a negative through
  the Flat engine with its fit, exposure, balance and crosstalk (a classic-engine negative is
  fitted afresh), no curves or modern sharpening (they belong to the editor), dust repair and
  orientation kept, converted to ProPhoto RGB (gamma 1.8) whatever the output space. The document's own setting is not
  changed, and a linked export records the flat spec, so updating it renders flat again.
- No clipping: `NegativeParams::flat_unclipped` histograms every sample of the scan through the
  Flat path (places, crosstalk) and widens all channels' density ranges about their middles by
  one factor (neutrals stay neutral) until at most 0.01 % of samples fall outside the curve's
  headroom. The export logs the factor, the clipped share before and after, and the output's
  min and max.
- Film only (2026-12-30): `rebate::FilmMask` leaves the holder and open light out of that
  histogram. The holder is dense and neutral in every channel and reaches the edge of the scan.
  Before, room for the holder widened the ranges of two Flextight Photo scans 3.7 and 4.0 times,
  and the picture got about a fifth of the output range; now 1.3 and 1.7 times. The holder comes
  out clipped to white. A negative on the classic engine is fitted on the pictures that frame
  detection finds, as slides were; the holder in its fit gave a blue cast. A Flat fit also takes
  in the clear film (`NegativeParams::keep_rebate`), so the rebate stays above black. Not in a roll
  fit: its ranges also serve Print, whose shadows would turn gray.
- Black-and-white negatives keep the whole scan in that histogram: a dense sky at the edge of the
  scan is as dense and neutral as the holder. On two such scans from the 848, a tenth of the
  picture was over the holder's density limit.
- Slides (#315): `SlideParams::flat_unclipped` lowers each channel's black and raises the white,
  the same for all channels, until at most 0.01 % of the pixels clip at each end. Samples that the
  sensor clipped (clear film, open light) do not count. A slide on the classic engine is fitted
  afresh, like a negative.
- Batch: File > Export Marked has a "Flat positive" preset: full-size 16-bit TIFF, no resize or
  output sharpening, file names with a `-flat` suffix. `flexctl --export x.tif --flat` does the
  same from the command line.
- The flat linear DNG variant already exists: the DNG export's "linear positive" content
  (`DngContent`) hands a negative's scene-linear positive to raw editors.

Left: the Lightroom check of gamma and primaries with the owner (open question above); the
sample roll acceptance test needs the owner's files.
