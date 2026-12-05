# Densitometer

Status: planned | Size: M | Group: Image processing and color
Depends on: zoom-and-pan (loupe), highlight-headroom-calibration (unclipped base for accurate
Dmin), library-management optional (per-roll statistics)

## Goal

Turn the scanner into a practical densitometer: point and area readouts of per-channel density
(log D) on the raw linear scan, film base density, frame Dmin/Dmax and density range, with a
loupe, for judging exposure and development and for calibrating the negative engines.

## Background

- Flexdrum keeps calibrated linear 14-bit data (Flexdrum flavor 3F stores it losslessly;
  `document.rs`). Linear transmittance T maps directly to density `D = -log10(T)`.
- Calibration: white gains make open light (no film) the reference, but FlexColor's target maps
  open light to about 106 % of full scale (17406 / 16383), so `T = v / 17406` is the transmittance
  relative to open light, and anything above 16383 is clipped (`docs/re/scan-flow.md` §4.2).
  With headroom calibration the whole film base range is measurable.
- Pedestal 35 is added after gain (`scan-flow.md` §4.2); subtract it before computing density.
- Dark noise (`darkStdDev`, about 16 on the owner's unit, `docs/re/3f-format.md` §14) limits the
  maximum measurable density: with a 14-bit range and that noise, readings above roughly
  D 2.5 to 3.0 become noise-dominated at a single exposure (inferred from the numbers; measure).
- The modern negative engine already works in log density (`negative.rs` `density`).
- Scanner densities are "scanner status" (the CCD's RGB filters), not Status M or Status A;
  readings are comparable between frames on this scanner, not directly with a lab densitometer
  (inferred; a calibration step can bridge it).

## Implementation ideas

- `crates/flexdrum-imaging/src/density.rs`: `density_at(image, x, y, radius) -> [f32; 3]`,
  `area_stats(image, rect) -> { mean_d, min_d, max_d, p01, p99, std }` per channel, robust to dust
  (percentiles, not raw min/max), pedestal and white target taken from the scan's provenance
  (`scan-provenance-metadata.md`).
- Film base: from the rebate regions found by auto-frame-detection, or a user-drawn area; report
  base+fog per channel.
- Frame summary: Dmin (above base), Dmax, density range, and the density of a user-chosen
  "subject" area; for negatives, compare against typical printable ranges per stock (stock
  database in `roll-cataloging-and-metadata.md`) to say "thin", "normal", "dense" (inferred
  guidance; label as indicative).
- Loupe: a magnified window following the cursor in the viewer with the sample area drawn and
  live readouts; pin up to N sample points that stay on the image and update as the user switches
  frames (useful for comparing frames of a roll).
- Engine calibration: use pinned points as references, for example a gray card frame: solve the
  modern engine's balance offsets so that patch is neutral; or a step wedge: fit the engine's
  curve to known densities.
- Optional calibration to a reference: scan a calibrated step tablet (Stouffer T2115 or similar),
  enter its published densities, fit per-channel correction from scanner density to true density.
- Roll report: per frame Dmin/Dmax/range in a table, exportable as CSV, to judge development
  consistency across a roll.

## Open questions and risks

- Flare and stray light in the 848 reduce measured high densities (inferred); a step tablet
  measurement will show how far readings can be trusted.
- Multi-pass/HDR (`multi-pass-and-oversampling.md`) extends the usable density range; until then
  show readings above the noise limit as "> D x.x".

## How to test

- Unit: density of synthetic transmittances, pedestal handling, percentile stats with injected
  dust specks.
- Simulator: the film function gives known transmittance; readouts must match within 0.01 D in the
  valid range.
- Hardware: a step tablet scanned at a few dpi values; plot measured vs published densities.
- Offscreen UI: pin a point, switch documents, `expect` readouts in `state`.

## Acceptance criteria

- Readouts match simulated densities within 0.01 D up to the documented noise limit, and on a
  step tablet the measured curve is monotonic and repeatable within 0.02 D between scans.
- A gray-card pick in the densitometer neutralises the modern engine's output.
