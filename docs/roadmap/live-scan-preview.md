# Live scan preview

Status: done | Size: M | Group: UI and workflow
Depends on: batch queue

## Goal

Show a scan while it runs, as FlexColor does: rows appear in the viewer as the scanner delivers
them, for previews and for batch scans of crops. Make the simulator take realistic time so this
(and everything else that waits on the scanner) can be tried without hardware.

## What exists

### Simulator timing (`crates/flextight/src/sim.rs`, `timing` and `SimSpeed`)

All numbers are **inferred, calibrate on hardware**. The RE notes give the integration-time limits
per take (`_kIntegrTime`, `docs/re/scan-flow.md` §2), 20 lines per READ and the raw line sizes
(§3.4), but no wall-clock figures. The model:

- One raw line = integration time read as microseconds + transfer of the raw line at 16 MB/s
  (FireWire 400 with SCSI overhead). The sim's auto-exposure gives 12000 at take 1 and 6250 at
  take 4 (Mainboard 12000, capped at 25000/take).
- Per READ 0.5 ms; SCAN (drum spin-up) 1.5 s; stop 0.4 s; each ScanMode step 0.25 s.
- Calibration costs what its white and dark reads cost (50 + 180 full-width lines).

Resulting image-stream times (plus calibration when it runs): 6x6 preview (take 4) about 16 s,
full 6x6 at 3200 dpi (take 1, 7992 x 7500 lines) about 124 s, a 1 cm crop at 800 dpi about 4 s.
Time scales with lines x line time, so a small crop is fast.

`SimSpeed` is a shared handle: a multiplier (1 realistic, 4, 16, 0 = instant) the sim reads on
every command, so a change applies mid-scan. The sim paces against a deadline, so the time spent
generating pixels counts toward the modeled time. `Sim848::new` is instant: unit tests never
sleep. The app's simulator (`Session::start`) is realistic unless `FLEXDRUM_SIM_SPEED` says
otherwise ("instant", "4", "16x"); the UI test harness defaults to instant unless a script sets
the variable. Settings > Scanner shows a 1x / 4x / 16x / Instant control while the simulator is
connected (not persisted).

### Row bands (`crates/flexdrum-session/src/session.rs`)

`Scanner::acquire_streaming` hands each finished row to a callback. The session worker batches
them with `RowBatcher` and sends `Event::Rows(RowBand)` at most every 100 ms and at least 16 rows
at a time (whichever is coarser), plus the remainder at the end, followed by a progress event.
Bands carry full-resolution rows with their index, width and the scan's row count.

### Live display (`crates/flexdrum/src/workspace/live.rs`)

- The window only queues bands. One background task at a time folds them into a small linear
  buffer (every k-th row, averaged over k pixels, long side at most 1024), develops the rows
  received so far and uploads the result. Bands that arrive meanwhile wait for the next task.
- Development uses the document's engine: previews fit the default setting of the current film
  and engine to the rows so far; batch jobs use the batch's shared setting (the target preview's).
  Sharpening and the color noise filter are skipped; the final document goes through the normal
  render path, unchanged. A finished preview's last live frame stands in until that render lands.
- Previews replace the viewer's content while they run. Batch jobs fill in over their crop on the
  preview they came from (the preview stays selected while a batch runs, so this is where the
  user is looking; a separate tile would duplicate the crop overlay). The unscanned part of the
  crop is dimmed.
- Orientation hook: `live::Orientation` maps scanner rows to viewer space: `to_view` for the
  developed image, `scanned` / `unscanned` / `advance_angle` for the rectangles and the direction
  the effects use. Previews use their display turn, batch jobs their crop's output orientation
  (`per-crop-rotation.md`).

### Placeholder effects (Settings > Interface > Live scan, persisted)

- **None**: a dark placeholder.
- **Blur** (default): the frame's previous preview, shrunk to 40 px and stretched by the GPU, at
  low opacity; without one, the newest row (48 px wide) smeared ahead of the scan line and fading
  out. Static between bands, so it costs nothing per frame and does not animate (good under
  reduced motion), while still looking alive. This is why it is the default.
- **Shimmer**: up to 80 x 12 small boxes ahead of the line, each twinkling on its own
  (`live::twinkle`: a hashed period of 0.5 to 1.6 s and phase per box, a random flash or none
  per cycle, fast rise and slower fall, so most boxes are dark at any moment). Near the line they
  take the hue of the newest developed row (80 samples, computed with each live frame), further
  out the accent; they fade with distance. Flashes are likelier for a moment after a band lands.
  Redrawn about 30 times a second only while a scan runs; frozen when `reduce_motion` is set.
- **Glowing scan line** (checkbox, default on): four stacked translucent quads; off draws one thin
  line.

Per-frame cost: no CPU image work per frame. Blur and None are 2 to 4 quads plus 1 to 2 images,
drawn only when a band lands (about 10 Hz). Shimmer adds at most 960 quads (one element per box;
only lit boxes are drawn, typically a few hundred), a hash and a few multiplies per box, and a
full window re-layout at 30 fps during a scan.

## Tests

- `flextight::sim` tests: modeled duration of preview vs crop vs full scan, speed parsing and the
  wall-time division, instant default, accumulated modeled time and pacing at 1000x.
- `session` tests: `RowBatcher` throttling with fake clocks; a paced sim scan whose bands arrive in
  order, cover every row once and respect the throttle.
- `live` tests: folding bands into the buffer, the orientation mapping, live development size.
- `tests/ui/live-preview.txt`: a 16x preview and a small native-dpi crop, checked mid-scan via
  `live: ... partial rendered` in the state dump (`wait-for` waits for it), then the final
  documents.

## Follow-ups

- Calibrate the timing model on the 848: time per line at each take, READ latency, drum spin-up,
  and whether `StartScanLimitDrumVelocity` slows long scans.
- Show live rows when the selected document is not the batch's preview (a small floating tile).
- Fit the live preview's levels once enough rows have arrived instead of on every band, if the
  tone shifting while it fills in proves distracting.
- Use the live rows for an early histogram and auto-exposure warnings.
