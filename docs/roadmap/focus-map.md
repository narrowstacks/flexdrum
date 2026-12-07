# Focus map and focus peaking (Proposed)

Status: Proposed | Size: M | Group: Scanning and hardware
Depends on: zoom-and-pan (loupe), autofocus (for the sweep data; the map works without it)

## Goal

Show whether a scan is sharp everywhere: a heatmap of local sharpness over the frame, focus peaking
in the loupe, and a warning when one side or the center is softer than the rest (film bowing,
curl, or a holder seated badly).

## Background

- FlexColor focuses once per scan, on a centered 55 mm span, with no check afterwards
  (`autofocus.md`, `docs/re/scanner-lifecycle.md` §4.7, confirmed).
- The 848 bends film round a virtual drum; FlexColor treats the frame as one focus plane (inferred
  sufficient in `autofocus.md`). Curled or thick film may not follow the drum evenly, and nothing in
  either app shows it today.
- The densitometer loupe already follows the pointer with a magnified render
  (`crates/flexdrum/src/workspace/densitometer.rs`); peaking can reuse it.

## Implementation ideas

- `crates/flexdrum-imaging/src/sharpness.rs`: local sharpness per tile (for example 64 px tiles of
  the final scan) from the energy of a band-pass filter normalized by local contrast, so flat sky
  reads "no texture" (gray, not red) instead of "soft".
- Viewer overlay "Focus map" (next to the clipping and dust overlays): tiles colored from soft to
  sharp, hidden where texture is too low to judge.
- Uniformity check after each final scan: compare left, center and right thirds (across the drum)
  and top versus bottom; if one region is clearly softer than the others while having texture, add
  a warning to the job's log line ("left edge softer than center: film may be bowed").
- Focus peaking in the loupe: tint edges above a sharpness threshold, like a camera EVF.
- With autofocus: optionally sweep at three points across the crop and record the spread of best
  focus positions; a large spread means the film is not following the drum.

## Open questions and risks

- Depth of field of the lens at high dpi is unknown; measure what spread is normal on flat film.
- Out-of-focus areas in the photograph itself (shallow depth of field) look like soft tiles. The
  warning should only fire on a smooth gradient across the frame, not on patches.

## How to test

- Unit: a synthetic image with blur growing from left to right; the map ranks tiles in order and
  the uniformity check fires; a uniformly sharp image does not trigger it.
- Simulator: add a tilt option to the focus model in `Sim848` (`crates/flextight/src/sim.rs`).
- Hardware: a deliberately curled 120 strip versus a flat one.

## Acceptance criteria

- The focus map shows the tilt on the simulator and on a curled strip, and stays quiet on flat
  film and on frames with intentional shallow depth of field.
