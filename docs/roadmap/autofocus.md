# Autofocus

Status: done (verified on the 848; on by default in the app) | Size: M | Group: Scanning and hardware
Depends on: hardware-bring-up-848

## Goal

Port FlexColor's per-scan focus correction, opt-in until verified on hardware, and extend it to
batches (one focus per crop) and to the preview (an optional focus check).

## Background

`docs/re/scanner-lifecycle.md` §4.7 and `docs/re/scan-flow.md` §1.2 step 6, all confirmed:

- Runs for final transmissive scans only, after calibration; preview never focuses.
- Range 20000 steps at 800 dpi or more; `n = R/50` lines; window at 2167.4666 dpi with both
  carriages offset by +R/2; `ScanCommand(6, 8)` steps both carriages 50 steps per line (inferred).
- `CalcFocus`: sum of squared neighbor differences over a centered 55 mm span, normalized by
  (max - min)^2, on luma. Best index b; if `1 < b < n-2`, `corr = (n/2 - b) * 50`, else fail.
- The correction is added to both carriage targets in `SetCurrentPositions`.
- Batch: `AutoFocusCropList` 0x3b2aba pre-computes focus per crop (`SetPreFocusCorrection`).
- `ScanRequest.autofocus` exists in `crates/flextight/src/scanner.rs` but nothing implements it yet.

## Done (sim)

- `crates/flextight/src/focus.rs`: `focus_score` (CalcFocus), `best_offset` (FlexColor's rule plus
  a parabola fit and a flat-sweep guard, `MIN_PEAK_RATIO`), `sweep_range`, `FocusUse`.
- `Scanner::focus_sweep` runs after calibration for final transmissive scans with
  `ScanRequest.autofocus`; the sweep uses the scan's take, the crop's x and width, and the drum
  line through the crop's center (inferred; FlexColor's window placement is not decoded).
  `ScanInfo.focus` records Off, Corrected(steps) or NoPeak.
- Simulator: `Sim848::focus_error` (`FLEXDRUM_SIM_FOCUS_ERROR`) blurs every line by one pixel per
  200 steps off sharp focus; SCAN (6, 8) runs a sweep. Tests find the error within 25 steps.
- `flexctl scan --autofocus`, `api::ScanSpec::autofocus`.
- App: "Autofocus before each scan" in the Scan section (`AppSettings.autofocus`, on by
  default). Every job of a batch sweeps its own crop, so a holder of frames lying at different
  heights is focused frame by frame (FlexColor precomputes the same per crop in
  `AutoFocusCropList`). Each sweep reads the crop's most detailed preview line
  (`ScanRequest.focus_line_cm` from `batch::autofocus_jobs`), kept 5 % inside the crop's edges.
- Recorded: the 3F's `AutoFocus` flag says whether it ran, the provenance `focus_offset` how far
  it moved the lens (Info section), and a sweep with no clear peak warns on its job.
- `tests/ui/autofocus.txt` scans 2000 steps out of focus and checks the correction.

- Check focus: the Scan section's "Check focus" button sweeps the selected crop (or the first)
  without scanning it and shows each lens position's sharpness in a popover, with where
  autofocus would move the lens (`Scanner::check_focus`, `workspace/focus_check.rs`). It works
  over the network too (`Command::CheckFocus`, `Event::FocusChecked`, wire version 4).
  `tests/ui/check-focus.txt`.

Verified on the 848 (2026-12-09): Check focus, autofocus scans and a batch in the app, and
`flexctl check-focus` and `scan --autofocus`. Checked again on 11 frames on it: sharper on 3, the
same on 8, softer on none (#558), so new installs of the app start with autofocus on. Settings
saved before that keep their value, and `flexctl scan` still needs `--autofocus`. Only the 848
is checked; the other models with autofocus use the same sweep.

## Implementation ideas

- `crates/flextight/src/focus.rs`: pure functions `focus_score(line: &[u16]) -> f64` and
  `best_offset(scores: &[f64]) -> Option<i32>` (unit-testable), plus `Scanner::focus_sweep(plan)`
  doing the I/O.
- Improve on FlexColor: fit a parabola through the best three scores for sub-step accuracy;
  reject sweeps whose peak is not at least N % above the median (flat score = no texture, keep 0).
- Focus at the crop's position, not only the frame center: choose the sweep line inside the crop
  with the most texture (from the preview).
- Store the applied offset in Flexdrum metadata (`scan-provenance-metadata.md`) and in the
  ImageDescription `AutoFocus` flag for FlexColor compatibility.
- UI: a "Focus" toggle on the scan panel (off by default until verified), plus a "Check focus"
  action that sweeps and shows the score curve in a popover.
- Simulator: add a focus model to `Sim848` (blur radius growing with |carriage - true focus|) so
  the sweep finds a known optimum.

## Open questions and risks

- `ScanCommand(6, 8)` semantics are inferred; if wrong the sweep reads a static line.
- Films that are not flat (curl) may need more than one focus point; the 848 bends film round a
  virtual drum, which FlexColor treats as one focus (inferred sufficient).

## How to test

- Unit: score and peak picking on synthetic sharp/blurred lines; parabola fit accuracy.
- Simulator: known defocus, sweep must return the correct offset within 25 steps.
- Hardware: scan a resolution target or grainy negative with focus off, FlexColor-style focus, and
  refined focus; compare grain sharpness (MTF50 on an edge if a target is available).

## Acceptance criteria

- Simulator finds the configured optimum; failure cases (flat field) return no correction.
- On hardware, focused scans are never measurably softer than unfocused ones over 10 frames,
  and the feature is then switched on by default.
