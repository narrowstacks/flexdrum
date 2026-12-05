# Multi-pass averaging, multi-exposure (HDR) and vertical oversampling

Status: planned | Size: L | Group: Scanning and hardware
Depends on: hardware-bring-up-848, highlight-headroom-calibration, channel-registration

## Goal

Reduce noise in dense areas (slides, overexposed negatives) by scanning a frame more than once or
at more than one exposure and merging, and by exposing the drum's vertical oversampling.

## Background

- `docs/resolution-and-improvements.md` items 5 and 6.
- Integration time is a SET WINDOW field; the CCD electronic shutter is set with opcode 0xE4
  (`docs/re/scanner-lifecycle.md` §4.4).
- FlexColor already oversamples vertically N times when the drum would move too fast
  (`StartScanLimitDrumVelocity`, `docs/re/scan-flow.md` §1.2 step 5) and downsamples on the host.
- Dark noise per unit is known (`darkStdDev` in CSourceInfo; 15.96 on the owner's unit,
  `docs/re/3f-format.md` §14).

## Implementation ideas

- `ScanRequest` gains `passes: u8` and `exposures: Vec<f32>` (relative integration factors).
- Merge in `crates/flexdrum-imaging/src/merge.rs`: register each pass to the first by
  cross-correlation of a central strip (drum registration error is unknown), then:
  - averaging: mean per pixel; noise drops by sqrt(passes);
  - HDR: per pixel, take the longest exposure that is not near clipping, scaled by the exposure
    ratio, with a smooth weight near the threshold (classic Debevec-style weighting, linear data).
- Output is linear and can exceed 14 bits after HDR: store as 16-bit linear with a recorded scale,
  or float in DNG/TIFF (`dng-output.md`, `bigtiff-and-large-scans.md`).
- Vertical oversampling: request `N x` drum dpi, box-average N lines on the host (exact FlexColor
  mechanism), expose as "Line averaging 1/2/4".
- Memory: merge streamingly line by line once registration offsets are known.

## Open questions and risks

- Drum registration between passes: if the film shifts by fractions of a pixel, merges blur.
  Measure on hardware before investing in the merge UI.
- Scan time multiplies; long exposures may hit the integration limits per take (`_kIntegrTime`).
- FlexColor-flavor 3F cannot carry HDR data; write the merged result in Flexdrum flavor only.

## How to test

- Unit: merge of synthetic passes with known noise; HDR merge reconstructs a ramp that clips in
  the short exposure.
- Simulator: add per-pass noise and a small random drum offset to `Sim848`; check registration
  recovers the offset and noise drops as expected.
- Hardware: dense slide shadows, compare noise in a flat dark patch (std dev) for 1, 2, 4 passes.

## Acceptance criteria

- 4-pass averaging lowers measured shadow noise by at least 1.7x on hardware with no visible
  double edges.
- HDR merge on a slide shows recovered shadow detail with no banding at the blend threshold.
