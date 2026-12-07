# Roll exposure report (Proposed)

Status: Proposed | Size: M | Group: Library and workflow
Depends on: densitometer, library-management, auto-frame-detection (rebate base)

## Goal

One view of a whole roll's negative densities, so a photographer can see at a glance whether the
roll was underexposed, overdeveloped, or metered inconsistently, frame by frame, and get a short
plain-language verdict.

## Background

- The densitometer measures film base, Dmin, Dmax, range and clipping bounds per frame or area
  (`crates/flexdrum-imaging/src/density.rs`); a "roll report: per-frame Dmin/Dmax/range table with
  CSV export" is a listed follow-up in `densitometer.md`. This item expands that follow-up into
  charts and interpretation.
- Rolls and frame numbers are in the library (`rolls`, `scans.frame_no`) and the stock database
  knows each stock's type and ISO (`stocks.rs`).
- Thin/normal/dense guidance per stock is also a listed follow-up of the densitometer.

## Implementation ideas

- Compute per frame from the raw linear data (cached in the library): base-corrected density
  percentiles (1st, 50th, 99th) per channel, clipped share, and the base itself.
- Report sheet (Library > Roll > Exposure report): a chart of each frame's shadow, mid and highlight
  density against frame number, the base as a line, and shaded "thin", "normal" and "dense" bands
  for the stock (defaults per film type until stocks carry their own).
- Verdicts from simple rules: shadows near base on most frames reads "underexposed about N stops";
  high highlight density with normal shadows reads "possibly overdeveloped (push)"; large spread
  between consecutive frames of the same scene reads "metering varied".
- Click a frame to open it; CSV export of the table.
- Base drift along the roll (fogged start, light leak at the end) shown as a warning.

## Open questions and risks

- Scene content drives density as much as exposure (a snow scene is dense); verdicts must speak in
  likelihoods and refer to the roll, not single frames.
- Stop estimates depend on the film's characteristic curve; without stock data use a nominal
  gamma (0.6 for color negative) and say it is approximate.

## How to test

- Unit: synthetic rolls built from the simulator with known exposure offsets and a push; the
  verdicts match.
- Manual: the owner's rolls with known metering mistakes.

## Acceptance criteria

- For simulated rolls 1 stop under and 1 stop pushed, the report gives the right verdict, and a
  correctly exposed roll gets "normal" with no warnings.
