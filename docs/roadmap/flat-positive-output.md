# Flat negative-to-positive output

Status: done-partly | Size: S | Group: Image processing and color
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
