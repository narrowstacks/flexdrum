# Classic tone tools

Status: done (follow-ups listed) | Size: M | Group: Image processing and color
Depends on: none. Issue #192; parity rows FC-TON-02, 03, 04, 05, 06, 08, 11.

## Goal

Give every FlexColor tone control a docked, live, undoable home in the Develop tab: levels with
Auto %, the black, white, gray and gradation pickers, per-channel curves, Midtone and Shadow
depth, neutral presets, and Auto on the current crop. Files must look the same in FlexColor:
everything is written to FlexColor's own keys with FlexColor's units
([re/image-pipeline.md](../re/image-pipeline.md) §I.3, §I.4).

## Done

- `flexdrum-imaging::tone`: levels in FlexColor's 8-bit units (stored 14-bit, `v << 6`), the
  pickers' math (shadow and highlight through the negative inversion, kept 10 levels apart, cast
  kept unless Remove cast or Alt; gray read through the full LUT without the neutral curves),
  neutral point, curves (normalize, up to 10 points, Bezier as FlexColor), the tone finder's curve
  input. `develop::auto_correct` fits on a crop. Print and Flat take the gradation curves after
  their develop (`curves::gradation_luts`, `negative::Modern::with_curves`).
- Knobs: Midtone, Shadow depth (Adjust); Shadow and Highlight for RGB and each channel, Auto %
  shadow and highlight (Levels).
- App (`workspace/tone.rs`): Levels and Curves sections, pickers on the viewer, curve editor
  (drag, click to add, double-click to remove, Bezier control polygon, marker), neutral presets,
  Auto on each new crop, state dump for tests. UI test `tests/ui/tone-tools.txt`.

## Decisions

- Auto and Image > Auto Adjust became FlexColor's Auto Corrections: they fit on the selected crop
  of a preview (else the whole image) and keep the other adjustments. Choosing a film or engine
  still refits from scratch, as before.
- "Auto on each new crop" is an app setting, off by default (FlexColor's default); a Print or
  Flat crop that follows a roll fit is skipped, so the roll stays shared.
- The RGB level moves all three channels by the same step (keeps the cast); a level that would
  cross the other end pushes it, so the slider never stalls.
- Midtone shows FlexColor's own number, (Gamma - 1) x 100, range 0 to 300; Shadow depth is the
  Lightness key, 0 to 100.
- The Auto % slider goes from -10 to 10 (0 means FlexColor's 0.8 %); a typed value goes from -50 to
  95, as FlexColor's fields do. Changing it, or a Remove cast switch,
  fits the levels again in the same undo step.
- Curves are stored in the Gradations key for every engine; for gray Print and Flat only the RGB
  curve applies, after the gray mix.
- Shadow, highlight and gray pickers are one-shot (the next click, then put away); the tone finder
  stays on until toggled, as FlexColor's gradation picker. Alt means per channel, as Option did.
- Curve points are removed by double-click, since a drag out of the editor is not tracked.
- Neutral presets are app settings (`neutral_presets`). FlexColor has no such files for scans: its
  `CNeutralization` presets are camera gains kept in its preferences. A scan's neutral point (Gray)
  travels in FlexColor's Histogram tool presets, which Setups import;
  a preset applies only to the engine family it was made with.
- No new `flexctl` subcommand: every value is a FlexColor key that `flexctl --preset` and the
  settings files already carry.

## Follow-ups

- Curve presets (FlexColor's Gradation Curves folder) and saving curves as presets.
- Keyboard nudging of a selected curve point.
