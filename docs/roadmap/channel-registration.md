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

## Measured on an 848 (2026-12-25)

Red and blue against green, by cross-correlation, on 15 scans from the
owner's 848 (6x6 at about 3200 dpi, 24x36 at 8000 dpi), all at take 1.

| Offset from green | Red | Blue | Checked on |
|---|---|---|---|
| Along the scan, mean of the frame | -0.11 to +0.10 px | -0.13 to +0.11 px | 15 scans |
| Along the scan, line by line, 95th percentile, 3200 dpi | 0.41 to 0.46 px | about the same, opposite sign | 3 scans |
| Same, 8000 dpi | 0.55 to 0.57 px | about the same, opposite sign | 3 scans |
| Across, at the picture's left and right edges | about 0.2 to 0.3 px outward | about 0.1 to 0.2 px inward | most of the 15 |

- **The drum's speed is not constant.** The offset along the scan swings with fixed periods of
  about 1.13 mm and 3.7 mm of film, the same at both resolutions. Blue shows red's offset with the
  sign turned, 12 lines (one line gap) later (correlation -0.95 to -0.99), as a speed error of the
  drum must. That the cause is the drive (motor or gears) is inferred.
- **A mean over the frame hides it.** The swings cancel out, so measure in windows of about 50
  lines or less.
- **Across the film** the offset grows in a straight line from the center, which is lateral
  chromatic aberration. It is alike for 6x6 and 24x36.
- **Flexdrum's previews** have a line gap of exactly 3 lines, so the rounding error above is
  FlexColor's only.
- **A trial correction works** on 2200-line strips of two 6x6 scans: a shift per line and a straight
  line across bring the spread along the scan from about 0.24 to 0.04-0.06 px, and the slope across to
  under 0.01 px. The strips were measured with the method that made the correction, so this is not
  an independent check.
- **The visible gain is small.** At 5x some colored edges on horizontal lines get weaker, and
  others stay. No other take, unit or film type was measured.

## Implementation ideas

- `crates/flexdrum-imaging/src/register.rs`: estimate per-channel offset (dy, and dx as a function
  of x for lateral CA) by correlating R and B with G; fit dx = a * (x - center) + b. dy needs a
  value per line, not one constant: fit red and blue together (blue is red's offset with the sign
  turned, one line gap later).
- Apply with a high-quality interpolator to R and B only, in linear light, before any other
  processing; store the fitted parameters in Flexdrum metadata, never alter the raw IFD0.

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
