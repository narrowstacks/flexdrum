# Match a negative to a reference image (Proposed)

Status: Proposed | Size: M | Group: Image processing and color
Depends on: modern-negative-engines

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
