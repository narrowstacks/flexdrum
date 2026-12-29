# Densitometer

Status: done-partly (follow-ups listed) | Size: M | Group: Image processing and color
Depends on: zoom-and-pan (loupe), highlight-headroom-calibration (unclipped base for accurate
Dmin), library-management optional (per-roll statistics)

Implemented (2026-12-05): the hardware-independent core.

- `crates/flexdrum-imaging/src/density.rs`: `Densitometer` turns linear values into transmittance
  `T = (v - 35) / white_target` and density, with the white target from the scan's provenance
  (17406 when it has none) and a noise limit `log10(white_target / (2 * dark std dev))` from the
  document's dark noise (D 2.74 at the 848's 16; the simulator's lower noise gives about 3.6).
  Point readings average transmittance over a 1, 5, 11 or 31 px box; area statistics give the
  density of the mean transmittance, 1st/99th percentile Dmin/Dmax (dust and pinholes do not set
  them), std, clipped share, and the 0.1th percentile of unclipped densities as a film base
  estimate. Large areas are strided to about 400 000 samples.
- Clipping is labeled, not hidden: a reading with any sample at full scale is "at most" (shown
  `≤0.03`; the film passed at least that much light, so the density is at most that), a reading
  past the noise limit is "at least" (shown `>2.74`), and a range with either end bounded is a
  lower bound. Bounded values are drawn in the warning color.
- Viewer tool (pipette in the view controls): a loupe follows the pointer with the magnified
  render, the sample box and live R G B readings; a click pins a point (up to 8), a drag measures
  an area, Alt-drag or middle-drag still pans. Points and the area are in film space, so they
  stay on the same film when the view turns. A click on a point selects it, a drag moves it.
- Card over the viewer, in Scan and Edit, while the tool is on (2026-12-23;
  `densitometer/card.rs`): what each point and the area read in words (tone and color cast),
  the output values and the density, the density range of the points, and actions for the
  selected one: make it neutral, set the black or white point (FlexColor conversion), mark it on
  the curve, use it as film base. Before this the readings showed only in Edit > Info, so points
  placed in Scan had no visible use.
- Each picture has its own points, area and film base (`densitometer/marks.rs`). For a picture
  with a file they are kept in `densitometer.json` in the config folder, with the sample size.
- Densitometer section in Info: the frame's or selected crop's base, Dmin, Dmax and range.
- Film base: estimated from the whole document (clearest unclipped film, which skips open light
  around the film), or set from a measured area ("Use as film base", e.g. the rebate).
- Engine calibration: "Neutral gray" solves the Print/Flat engine's red and blue balance so the
  measured area comes out neutral (`NegativeParams::neutral_balance`, `develop::neutral_balance`),
  clamped to the balance sliders' range, as one undo step.
- Tests: synthetic transmittances within 0.01 D up to the noise limit, pedestal handling, white
  target, bounds, dust/pinhole robustness, striding, base estimate next to open light, a
  simulator scan of the test chart read within 0.01 D, gray card balance through the Print
  engine, and `tests/ui/densitometer.txt` (hover, pins across documents, area, base, balance).

## Follow-ups

- Highlight headroom calibration: with a white target under full scale the base and thin areas
  stop clipping and the `≤` markers mostly go away; nothing here changes.
- Per-channel area noise limit: an area mean is less noisy than one pixel (by the square root of
  the sample count); the limit is per reading for now. Measure the real limit on the 848 with a
  step tablet (flare will lower it).
- Pedestal from the scan: 35 is a constant; store it in provenance when the driver reports it.
- Rebate base from auto frame detection instead of the whole-document estimate.
- Thin/normal/dense guidance per stock (needs the stock database in roll cataloging).
- Step wedge: enter a tablet's published densities and fit a per-channel correction to true
  density; fit the engine's curve to a wedge.
- Roll report: done as the [roll exposure report](roll-exposure-report.md) (per-frame table,
  chart, verdict, CSV).
- Black and white points for Print and Flat, once those engines have the controls.
- Readings on 100 % tiles once tiled rendering exists (readings already use the full-resolution
  linear data; only the loupe picture comes from the screen render).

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
