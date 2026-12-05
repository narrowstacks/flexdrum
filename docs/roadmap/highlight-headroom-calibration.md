# Highlight headroom in calibration (Proposed)

Status: Proposed | Size: M | Group: Scanning and hardware
Depends on: hardware-bring-up-848

## Goal

Stop clipping the brightest parts of the film in raw/linear output by calibrating gains to a
target below 14-bit full scale.

## Background

- FlexColor's white gain target for the 848 is 17406 on a 16383 scale, so open film base maps to
  about 106 % and clips (`docs/re/scan-flow.md` §4.2, `docs/re/scanner-lifecycle.md` §4.5,
  confirmed values; intent inferred).
- For negatives the film base is the brightest thing in the frame, and the modern negative
  engines divide by it (`crates/flexdrum-imaging/src/negative.rs`). A clipped base means a wrong
  base estimate and lost highlight separation in the densest negative areas (thin positive
  shadows are fine; the clipped region is the film base and near-base densities). Impact on real
  scans is inferred and should be measured.
- Slides: clear areas (sprocket holes, rebate) clip; image highlights usually do not.

## Implementation ideas

- `crates/flextight/src/calibration.rs`: make the target a parameter. Modes:
  - `FlexColor` (17406, identical output to FlexColor, used for the strict 3F flavor);
  - `Headroom` (e.g. 15000, about 0.13 stop below full scale), default for Flexdrum raw.
- Record the target in Flexdrum metadata so the pipeline can scale back to FlexColor levels when
  the classic engine renders (multiply by 17406/target before the classic LUTs), keeping classic
  output unchanged.
- Measure the clip fraction on each preview and warn if more than 0.1 % of image pixels sit at
  16383.

## Open questions and risks

- Lower target means slightly fewer levels per stop at the top; at 14 bits this is negligible.
- The integration time is set by firmware auto-exposure; headroom must come from the gain, not the
  exposure, or calibration may fail the 0x900 saturation path.

## How to test

- Unit: gain table for both targets; classic render of a headroom scan scaled back equals the
  FlexColor-target render within 1 level.
- Simulator: set `white_level` near full scale, verify no clipped base with `Headroom`.
- Hardware: scan a color negative with both targets, count pixels at 16383 in the rebate.

## Acceptance criteria

- Flexdrum-flavor scans of color negatives have no clipped film base.
- Strict FlexColor 3F output stays bit-identical to the current FlexColor-target path.
