# Sub-pixel RGB channel registration (Proposed)

Status: Proposed | Size: M | Group: Image processing and color
Depends on: hardware-bring-up-848 (to measure the real error)

## Goal

Remove color fringing caused by the trilinear CCD's line gap not landing on whole output lines,
by measuring and correcting residual R/B offsets against G with sub-pixel accuracy.

## Background

- The 848's CCD has separate R, G, B rows 12/take lines apart; the host realigns by taking R from
  line k + 2g, G from k + g, B from k (`docs/re/scan-flow.md` §3.3, §4.3, confirmed).
- In previews the gap is `round(12/take * yScale)` with a fractional `yScale`, so the true offset
  is generally not an integer and up to half a line of misregistration remains (formula confirmed;
  visible effect inferred). With vertical oversampling or drum-velocity limiting (`N` x), the
  final scan gap is `12/take * N`, an integer, so finals are likely fine unless the drum speed
  varies.
- Lens lateral chromatic aberration across the field is a separate horizontal effect; FlexColor's
  scanner path has no correction for it (`PreCorrect` covers vignetting/CA only for cameras,
  inferred from `scan-flow.md` §4.6, §4.7).

## Implementation ideas

- `crates/flexdrum-imaging/src/register.rs`: estimate per-channel offset (dy, and dx as a function
  of x for lateral CA) by phase correlation of R and B against G on high-gradient tiles; fit
  dy = const and dx = a * (x - center).
- Apply with a high-quality interpolator to R and B only, in linear light, before any other
  processing; store the fitted parameters in Flexdrum metadata, never alter the raw IFD0.
- Measure on hardware first: if final scans show under 0.1 px error, apply only to previews.

## Open questions and risks

- Interpolating R and B softens them slightly; only correct when the measured error exceeds a
  threshold (for example 0.2 px).

## How to test

- Unit: synthetic image with R and B shifted by known fractional amounts; recovered within 0.05 px.
- Simulator: `test_chart` already exposes misregistration as fringes; add a fractional gap option
  to `Sim848`.
- Hardware: high-contrast edges (slide mount, resolution target) at several takes.

## Acceptance criteria

- Measured residual misregistration under 0.1 px after correction on the hardware test set, and
  no correction applied when the error is already below threshold.
