# Match a negative to a reference image

Status: done-partly (manual registration and the owner's lab-scan check open) |
Size: M | Group: Image processing and color
Depends on: modern-negative-engines

Implemented (2026-12-06): "Match reference..." in the Negative section (Print and Flat engines)
and `flexctl match SCAN --reference PICTURE [--flat] [--amount A] [--out-dir DIR] [--save OUT]`.
Code: `crates/flexdrum-imaging/src/reference.rs`, `NegativeParams::develop_pixel` and
`take_look` (`negative.rs`), `develop::match_reference` and `develop::take_look`.

## Done

- **Reading the reference**: JPEG, PNG or TIFF (8 or 16 bits, RGB or gray) through the `image`
  crate, with its embedded ICC profile (Little CMS converts it to Lab); no profile, or one Little
  CMS refuses, is read as sRGB and the match says so. Reduced to 512 px on the long side.
- **Registration**: the scan is rendered with the frame's current parameters and both pictures
  become Lab pyramids (512 px down to about 96 px). A coarse search tries the eight quarter turns
  and mirrorings, about 26 scales (the reference covering from under a third of the scan's width
  to a little more than the scan) and every shift, scored by normalized cross-correlation of L*,
  a* and b* (color counts as far as the reference has color: it tells apart placements lightness
  alone cannot, and per-channel correlation ignores a different white balance). The best eight
  are refined level by level (scale, tilt within 8 degrees, position). Refused when the best
  score is under 0.6, when the tilt is pinned at its limit, or when the reference would cover
  under 10 % of the scan (a smooth picture fits a small patch of almost anything); a warning
  under 0.8 and when another placement scores within 0.03.
- **Fit**: up to 8000 reference pixels that land on picture (not open light or the holder), away
  from the reference's border, not clipped (any channel outside 1 to 99 %) and not on its
  strongest fifth of edges (where a slight misregistration would count). Each is compared in
  CIE Lab with the engine's render of the scan's linear data at the same place, computed
  directly from the parameters (`develop_pixel`, equal to the engine's tables within 2e-3).
  Levenberg-Marquardt with numeric derivatives, within the sliders' ranges, reweighted three
  times with a Cauchy loss (scale 20, 8, 4 Delta E) so dust, retouching and local edits weigh
  little, plus a weak pull of every value toward its start so what the picture does not show
  stays where the user had it. Fitted: exposure, red and blue balance (green keeps its own),
  contrast (Print) or the green density range (Flat), the red and blue density ranges relative
  to their start (0.6 to 1.6), and crosstalk. B&W: exposure and contrast on lightness only.
- **Report**: mean and 90th percentile CIE76 Delta E of the start and of the fit, the
  registration (turn, mirroring, tilt, coverage, score) and warnings (loose or ambiguous
  registration, no profile, a value at the end of its range, mean Delta E over 8 left).
- **Apply**: one undo step. The frame takes the fit's exposure, balance, contrast and crosstalk,
  and each density range is scaled as the fit scaled the start's; a frame that follows its roll
  stores the new ranges as the roll's too. With "Apply to roll" (shown for a frame on a roll),
  every open document that follows the same roll takes the same look. The Negative section
  keeps the last result as a note; the status line has the warnings.

- **Strength** (2026-12-25): the "Strength" slider (the knob `MatchAmount`). The setting
  keeps what the match changed (`negative::ReferenceMatch`: what it adds to exposure, balance,
  contrast, crosstalk and tone, and what it multiplies the ranges by), so the slider works after the
  file is saved and opened again, and edits made after the match stay on top of it. With "Apply to
  roll" it moves the roll's matched frames together. New density ranges (Auto, a roll fit, "Use
  roll fit") end the match, because it is part of the ranges it was fitted on.
- **Compare** (2026-12-25): "Compare with reference" opens before/after with the reference as the
  "before" (`BeforeKind::Reference`). `reference::Picture` keeps the file in 8 bits at up to the
  working copy's size, and while the comparison shows, `Picture::lay` puts it on the scan's pixels with the match's `Placement`, and it
  takes the scan's crop and turns as the render does. Kept in memory until the picture closes.

### Validation (2026-12-06)

`crates/flexdrum-imaging/tests/reference.rs`. Targets developed with exposure +0.45, balance
(+0.04, 0, -0.05), contrast 1.4, crosstalk 1.1; matches start from the default fit (0, 0, 1.0,
0.7). "Render" is the mean Delta E of the fit's render of the whole picture to the target's.

| scan | reference | fit (exposure, red, blue, contrast, crosstalk) | Delta E samples | render |
|---|---|---|---|---|
| simulator 6x7 | picture, PNG | +0.452, +0.042, -0.054, 1.399, 0.73 | 22.7 to 0.32 | 0.02 |
| simulator 6x7 | tighter crop, turned, 60 %, JPEG | +0.447, +0.040, -0.056, 1.373, 0.73 | 23.2 to 1.36 | 0.37 |
| simulator 6x7 | mirrored, 150 %, curve x^0.9 | +0.518, +0.043, -0.055, 1.334, 0.69 | 24.2 to 0.48 | n/a |
| simulator 6x7 | whole scan with holder, exp +0.6 | +0.589 | 21.9 to 3.1 | 0.40 |
| color chart | picture, PNG | +0.449, +0.040, -0.050, 1.402, 1.10 | 19.7 to 0.11 | 0.05 |
| color chart | tighter crop, turned, 60 %, JPEG | +0.447, +0.033, -0.050, 1.401, 1.09 | 20.6 to 1.56 | 0.35 |
| color chart | mirrored, 150 %, curve x^0.9 | +0.537, +0.041, -0.051, 1.341, 1.09 | 21.8 to 0.23 | n/a |
| color chart, Flat | picture, JPEG | +0.440, +0.040, -0.051, n/a, 1.09 | 12.9 to 0.66 | 0.25 |

The simulator's scenes have one tint each, so crosstalk is not visible in them and stays near
its start (the pull); the color chart (24 patches over a gradient, recorded like the simulator's
film) shows it, and there every setting comes back within a slider step or two. A picture of
something else (stripes and blocks; `tests/ui/fixtures/dusty.tif`, a smooth gradient with dust)
is refused. A match takes well under a second on the 512 px working pictures.

Real scan (the owner's 6x7 color negative, `flexctl match`, not a lab scan): against FlexColor's
own corrected preview stored in the 3F (the classic engine, a different renderer), mean Delta E
went from 16.2 to 2.4 (contrast went to its floor, 0.4: FlexColor's preview is flat), and the
matched render is visibly closer to FlexColor's than the default fit in a side-by-side. Against
Flexdrum's own render with crosstalk off, turned, cropped and resized with `sips`, the fit found
crosstalk 0 and moved nothing else by more than 0.01 (Delta E 3.3 to 1.9 over 8-bit JPEG).

## Decisions

- The reference is read once and not stored (not in the library, never in the 3F): the fit's
  result lives in the setting as ordinary adjustments; storing references would need a library
  schema change for little gain.
- Registration by multi-scale normalized cross-correlation of Lab, not feature matching: no new
  dependency, robust to the reference's own tone curve and white balance, and the eight
  orientations make phase correlation's rotation handling unnecessary. No manual corner
  dragging yet (a follow-up); a failed registration is refused with a reason instead.
- Fitted values are the engine's own (the sliders, the density ranges, crosstalk), not a
  residual tone curve: the result stays editable with the existing controls, and the remaining
  Delta E reports what the engine cannot express.
- The green channel's balance is left as the user set it (exposure covers it), and the green
  range is fixed for Print (contrast covers it), so no two fitted values do the same thing.
- A weak pull toward the starting values keeps unobservable values (crosstalk on a picture with
  few colors) where they were instead of letting them drift.
- References must cover at least 10 % of the scan's area: smooth pictures fit small patches of
  any scan. Match on the frame's own scan, not on a strip preview, when the reference is one
  frame of many.
- "Apply to roll" changes the open documents that follow the roll; documents not open are not
  touched (the library has no roll-wide settings store).
- Phone photos of prints and lab scans are treated as a starting point: the UI says so, and a
  mean Delta E over 8 left after the fit adds a warning.

## Follow-ups

- Manual registration (drag the reference's corners) when the automatic one fails.
- The acceptance criterion's real half: the owner's lab scans against Flexdrum scans of the same
  frames, judged side by side.
- Optional residual tone curve for references the engine cannot reach.

## Goal

Load a reference picture of the same frame (a lab scan, a minilab print photographed with a phone,
an earlier scan) and fit the negative engine's settings so the Flexdrum render matches its color
and tone. A quick way to start from a look the user already likes, then refine.

## Background

- The Print and Flat engines are driven by `NegativeParams` (`crates/flexdrum-imaging/src/negative.rs`):
  film base, Dmin and Dmax per channel, exposure, per-channel balance as density offsets, and a
  crosstalk strength. Every value is continuous, so a fit is a small optimization.
- `NegativeParams::neutral_balance` already solves balance from a gray area picked with the
  densitometer; this item generalizes it from one gray patch to a whole picture.
- A roll fit (`crates/flexdrum-imaging/src/roll.rs`) shares params across frames; matching one frame
  of a roll can update the roll fit so every frame inherits the look.

## Implementation ideas

- Import a JPEG, PNG or TIFF as a reference for the selected document (stored in the library next
  to the scan, never in the 3F).
- Register reference to scan: downsample both to about 512 px, try the four rotations and a mirror,
  then a similarity transform from feature matching or phase correlation; let the user confirm or
  drag corners if it fails.
- Fit: minimize the color difference (in Lab, with a robust loss that ignores dust, borders and
  clipped areas) over exposure, balance, Dmin/Dmax and crosstalk; optionally a residual tone curve.
  Lab scans are usually lightly sharpened and saturated; fit color and tone only.
- UI: "Match reference" in the Negative section, with a before/after split of reference against
  render and an amount slider; one undo step.
- Option "Apply to roll": fit once, store as the roll's params.

## Open questions and risks

- Phone photos of prints carry the phone's own color processing and the room light; treat matches
  as a starting point and say so.
- Lab scanners clip highlights and shadows; the robust loss and a mask of clipped reference pixels
  keep those from pulling the fit.

## How to test

- Unit: render a simulator negative with known params, use that render as the reference, start from
  defaults; the fit recovers the params within slider precision.
- Unit: the same with the reference rotated, cropped and JPEG compressed.
- Manual: the owner's lab scans against Flexdrum scans of the same frames.

## Acceptance criteria

- On the synthetic test the recovered render is within dE 2 of the reference, and on real lab
  scans the matched render is judged closer to the lab scan than the default in a side-by-side.
