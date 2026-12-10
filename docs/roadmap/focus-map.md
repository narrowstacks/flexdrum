# Focus map and focus peaking

Status: done-partly (hardware check and the three-point sweep pending) | Size: M | Group: Scanning and hardware
Depends on: zoom-and-pan (loupe), autofocus (for the sweep data; the map works without it)

Implemented (2026-12-06), from image data alone (no autofocus yet):

- Metric (`crates/flexdrum-imaging/src/sharpness.rs`): luma as square roots of the 14-bit
  levels, cut into 4 x 4 pixel blocks. A block's sharpness is its steepest 1-pixel step over its
  tonal range (about 1 for a crisp edge, toward 0.2 when blurred); blocks whose range is below
  8 % of the frame's tonal range or 2.5 times the noise (10th percentile of all blocks' ranges)
  are not judged. A tile (64 px of the scan, smaller for small images) is the median of its
  judged blocks, and is judged when at least 8 % of its blocks are. `FocusMap::relative` scales
  tiles to the frame's 90th percentile. About 0.1 to 0.25 s for a 40 to 63 MP scan, off the UI
  thread.
- Soft-side check (`FocusMap::check`): compares left, center and right thirds (across the drum)
  and top, middle and bottom thirds, leaving out the outer ring of tiles (film edge, holder). A
  third warns when its median is under 0.8 of the sharpest third's, every band across the frame
  agrees (each under 0.9), and position along that axis explains at least 45 % of the spread of
  log sharpness (`FocusMap::explained`). Messages name sides as the picture is shown: "right
  edge softer than left edge: film may be bowed", "center softer than ...", "left and right
  edges softer than center".
- Focus peaking (`FocusMap::measure_peaks`): in tiles at least 0.75 of the frame's sharp level,
  blocks that crisp (and at least 0.3) mark their edge pixels, both sides of the step, measured
  at the scan's resolution and pooled onto the working copy's grid; drawn a pixel thicker so it
  reads at loupe scale. The tile gate keeps blur out: a blurred thin line still has steep edges.
- App: View > Focus Map (F) and the aperture button in the viewer bar draw the map over the
  picture (red soft, yellow, green as sharp as the frame gets, clear where there is no texture)
  over the picture dimmed to gray (`render::focus_backdrop`, made once per render), so the
  tints do not mix with the picture's colors. A note at the top left gives the warning, "even
  across the frame" or "too little texture", with a soft-to-sharp legend.
  Focus peaking shows in the densitometer's loupe (Info tab checkbox, View > Focus Peaking in
  the Loupe), tinting crisp edges magenta. The measurement runs once per document in the
  background (`render::Focus`); orientation and skew only redraw the overlay
  (`render::focus_overlay`, cached by `focus_key`), so slider drags and zoom never re-measure.
- After each final scan the full-resolution scan is measured in the background with the rest of
  the document; a soft side becomes the job's line in the queue (warning icon), is appended to
  the status message and logged. Nothing is written to the 3F.
- Simulator: `FLEXDRUM_SIM_FOCUS_TILT=<mm>` (`SimConfig::focus_tilt_mm`) tilts the film: sharp
  at the left of the field, box-blurred by up to that radius at the right (a pixel apart, up to
  16 px).
- `flexctl focus FILE` (or `--sim-tilt MM` for the simulator's preview) prints the map as a
  grid of digits, how much position explains, and the check.
- Tests: unit tests on synthetic texture (sharp and blurred halves, blur growing across, uniform
  frames, a sharp disc on a soft background, soft center, flat areas, side names under turns,
  peaking), the overlay's colors and orientation, the simulator's tilt, and
  `tests/ui/focus-map.txt` (map, note, peaking in the loupe, the queue warning after a scan).

## Decisions

- Metric: steepest step over block range instead of the planned band-pass energy ratio. The
  energy ratio depended on what the picture shows: on a real 3200 dpi scan (`city-005`) foliage
  read twice as sharp as in-focus building edges and the check fired falsely.
- Measure the full-resolution scan, not the 2400 px view: at view size a few pixels of defocus
  disappear. It is measured once per document and only redrawn for orientation and skew.
- Normal spread on flat film (open question 1): thresholds (0.8 per third, 0.9 per band, 45 %
  explained) are set from the simulator, synthetic tests and two real 848 scans, which stay
  quiet. They are constants in `sharpness.rs`, to revisit with hardware.
- Shallow depth of field (open question 2): the warning needs the soft third softer in every
  band across the frame and position to explain most of the spread, so a sharp subject on a soft
  background stays quiet. A picture whose focus falls off smoothly along a frame axis (a wall
  shot at an angle) can still warn; the wording says "may be".
- Map and peaking toggles are window state, not saved settings, like the dust mask overlay.
- Peaking only in the loupe, as the item says; the map draws over the whole picture.
- The warning stays in the app (queue, status, log); no file field is written.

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

## Follow-ups

- Hardware: a deliberately curled 120 strip against a flat one, and the normal spread on flat
  film at high dpi (acceptance criterion "shows the tilt on a curled strip" is pending hardware).
- With autofocus: sweep at three points across the crop and record the spread of best focus
  positions; tell film bowing from depth of field in the picture.
- A legend or hover readout for the map, and peaking over the whole viewer when zoomed in.
