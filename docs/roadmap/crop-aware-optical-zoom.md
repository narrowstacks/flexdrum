# Crop-aware optical zoom and honest resolution

Status: done-partly | Size: M | Group: Scanning and hardware
Depends on: hardware-bring-up-848 (verification), crop-editing (UI)

## Goal

Zoom the 848's optics to the crop width whenever possible so the crop gets true optical pixels,
never upsample silently, and show the real dpi live while the user edits a crop.

## Background

- `docs/resolution-and-improvements.md`: horizontal resolution is set by optics; a narrower field
  stays centered on the optical axis; FlexColor only zooms to the crop in "true resolution" mode
  (resize level 3) and otherwise scans the full width and spline-upsamples 15 to 60 %
  (`docs/re/scan-flow.md` §5.2, resize limits 1.15 / 1.60).
- `MoveCropForTrueResolution` 0x399978 shifts the crop to keep the field centered.
- `SafeOpticalSettings` caps one branch at < 6300.4 dpi (`scanner-lifecycle.md` §3.4), inferred
  to limit non-HiRes 35 mm.
- Done: `ScanRequest.zoom_to_crop` and `optics::clamp_field_width` in
  `crates/flextight/src/scanner.rs` `plan_scan`; the resolution planner reports native dpi.

## Implementation ideas

- Planner: given a crop (cm in frame coordinates), compute the narrowest centered field that
  contains it: `field = 2 * max(|left - axis|, |right - axis|)`, clamped to the 8000 dpi limit and
  to `SafeOpticalSettings`. An off-center crop gets less zoom; report how much.
- UI: while dragging a crop, draw the centered zoom window and the resulting true dpi and pixel
  size in the status bar; offer "center crop for max resolution" when the crop is off-axis.
- Output: native optical pixels always; any resize is an explicit export option with the
  resampler named.
- For FlexColor-flavor 3F, write `ResizeLevel` and `Resolution` so FlexColor shows the same size.

## Open questions and risks

- Focus and calibration at unusual zoom positions are untested; the focus model is fitted to four
  factory points (`scan-flow.md` §5.4).
- White calibration is over the full CCD width at the scan's take; at high zoom the illuminated
  edges change (`WhiteCalibrationCalcInfo`).

## How to test

- Unit: planner tests for centered, off-center and too-wide crops (`plan_scan` is pure).
- Simulator: scan a test chart crop zoomed vs unzoomed; the zoomed one must have more pixels per
  chart cell and no interpolation (check the grid lines' width).
- Offscreen UI: script draws an off-center crop and checks `state` shows the reduced dpi.
- Hardware: resolution target at a centered 3 cm crop of 6x6, expect about 6770 dpi.

## Acceptance criteria

- Status bar dpi equals the dpi of the written file for every test crop.
- No output file is ever larger than the native optical pixel count unless the user chose a resize.
