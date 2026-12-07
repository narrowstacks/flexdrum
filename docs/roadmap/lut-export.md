# Export a look as a 3D LUT (Proposed)

Status: Proposed | Size: M | Group: Files and formats
Depends on: modern-negative-engines, dng-output or flat-positive-output (a defined input encoding)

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
