# Roll exposure report

Status: done-partly (thresholds not yet tuned on real rolls; follow-ups listed) | Size: M | Group: Library and workflow
Depends on: densitometer, library-management, auto-frame-detection (rebate base)

Implemented (2026-12-06):

- `flexdrum_imaging::exposure`: `measure` finds a frame's picture and samples its rebate
  (`rebate::sample`), then takes the 1st, 50th and 99th percentile densities of the picture per
  channel (shadow, mid, highlight for a negative), the 0.1th percentile, and the share of clipped
  pixels. `report` takes the roll's film base as the median of the frames' rebate bases, nets
  every frame against it, bands each frame's shadows (thin, normal, dense) and writes the
  verdict and findings (verdict, details, warnings, notes). Text, CSV and JSON output.
  `exposure::synthetic` makes negatives with a known exposure, push and fog on a nominal curve
  (straight line of gamma 0.6 with a soft toe) for the tests and fixtures.
- `flexdrum_library::exposure`: `Library::exposure_report(roll)` and `report_files(paths)` read
  each frame's stored linear preview (the 3F's IFD2, full file when there is none), measure the
  frames on all cores and leave out positives, missing and unreadable files with a reason. 8
  frames take about 0.1 s (debug build). The roll's EI, box ISO (else the stock list's) and
  recorded push become notes.
- Library view: with a roll picked, "Exposure report" in the grid's header replaces the grid with
  the report (the details panel makes room): the findings, warnings marked, a chart of each
  frame's shadow, mid and highlight density over the base drawn with GPUI paths (the base as a
  line, each frame's own rebate base as a tick, red when it drifted; thin, normal and dense
  shadow bands shaded), the frame table, and "Export CSV...". Clicking a frame in the chart or
  table opens it; picking another roll in the sidebar moves the report to it.
- `flexctl roll report FILES...` or `--library-roll ROLL [--library DB]`, with `--json` and
  `--csv FILE`.
- Tests: synthetic rolls in `exposure.rs` (normal and half a stop either way read normal with no
  warnings; one stop under reads "Underexposed, about 1 stop"; pushed one stop reads "possibly
  overdeveloped (pushed)"; two stops over reads overexposed and one over stays normal; a
  bracketed scene warns of metering; fog on the first frames warns of base drift; no rebate or
  fewer than three frames give no verdict), the library roll and its files giving the same
  report, positives left out; UI `tests/ui/roll-exposure-report.txt` (report, bands, CSV,
  following the sidebar's roll, no verdict without rebate, opening a frame from the chart).

### Decisions

- Scale: the full scale (`DensityScale::full_scale`), the one rebate sampling reports the film
  base on, so net densities need no conversion between scales (#25 tracks moving both).
- Verdicts read the channel mean of the net densities; per-channel values stay in the table,
  CSV and JSON.
- Thresholds (constants in `exposure.rs`, tuned on the nominal curve, conservative): a frame is
  thin when its shadows (1st percentile) are under 0.06 D over the base and dense over 0.40 D (a
  normal frame sits about 0.12); the roll reads underexposed or overexposed only when at least
  60 % of at least three frames are thin or dense. The stop count inverts the nominal curve
  (gamma 0.6) from the median shadow, to the half stop; "at least" once the shadows reach the
  base. Possibly pushed: median highlight-to-shadow range over 1.45 D (normal development of an
  average scene is about 1.2). Metering varied: at least two consecutive pairs whose mid and
  highlight both moved by 0.25 D or more in the same direction and within 0.12 D of each other
  (the same scene shifted, about 1.4 stops). Base drift: a frame's rebate 0.05 D or more denser
  than the roll's base.
- No rebate on any frame: no exposure verdict and no bands (the base estimated from the clearest
  film cannot place the shadows); push and metering findings still apply.
- Scene content: every verdict names the roll, says "likely" or "possibly", and the report
  closes with a note that scene content moves density too.
- No cache table: frames are measured from the stored previews each time the report opens,
  which is fast enough and needs no schema migration.
- Thin, normal and dense are the same for every negative stock for now (one nominal curve).
- Synthetic rolls come from a film model in `exposure::synthetic` rather than the scanner
  simulator, whose strip scene has no exposure or development knobs.

### Follow-ups

- Per-stock curves and bands once stocks carry their own (the densitometer's thin/normal/dense
  guidance per stock).
- Validate the thresholds on the owner's rolls with known metering mistakes; tune if needed.
- Same-scene detection for metering (comparing the frames' thumbnails) instead of the shape of
  the density distribution.
- A cached measure per scan in the library (with the next schema change) if large rolls feel
  slow; report for a selection or a folder in the app, not only a cataloged roll.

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
