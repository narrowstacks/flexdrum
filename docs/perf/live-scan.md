# Live scan view (2026-12-09, #346)

While a preview or batch scan runs, rows fill in on screen (`workspace/live.rs`). This note
records what a live frame cost, what changed and what is left. Found in the older-Macs
investigation (#344).

## Method

`flexdrum-uitest` `bench scan-rich N scan` (connect the simulator and start a preview), debug
build, upstream GPUI, 1440x900 offscreen window, `FLEXDRUM_SIM_SPEED=1 FLEXDRUM_BENCH_NATURAL=1`,
with and without `FLEXDRUM_UITEST_ANIMATE=1` (animations get their frame callbacks). Each build
ran 3 times alternating under the shared build lock; the counts were the same in every run.
Debug overstates CPU. For the whole-scan figures, a 50 s run (`bench scan-rich 3000 scan`), and
`sample` over 10 s from 15 s into it.

Counters (see [panning.md](panning.md)): `workspace_renders` counts frames drawn (the root holds
`Workspace` uncached on upstream GPUI, so it renders whenever anything draws; the live view's own
redraws count here too); `region_renders` counts the regions other than the viewer (left and
right panels, filmstrip) built again, which only a `Workspace` notify does.

## What a live frame did

- Each band (a throttled group of rows, at most every 100 ms) was folded into the 1024 px live
  buffer, and then **every row received so far** was developed again; for a preview the
  auto-levels fit was redone on all of them first. `sample` put 960 of 1883 busy samples (about
  half the process's CPU in mid-scan) in `develop_live`, 928 of them in `develop::fit_with`.
- When the frame landed it notified `Workspace`, so the panels and filmstrip were built again for
  a change only the live view shows.

## Changed

1. **A frame develops only the new rows** (`LiveDevelop`). It keeps the developed rows, the
   setting and its engine between frames. The engine is `develop::look_engine`, the setting's
   per-pixel stages (no sharpening, color noise filter or dust repair, which look at
   neighbors), so a band develops exactly as it would in the whole buffer. A batch job's setting
   is fixed. A preview is fitted on the first band, fitted again each time the rows have doubled,
   and frozen once a fit has seen half the frame (`refit_due`); each refit develops the rows so
   far again, so a whole scan develops about twice its rows. Test:
   `the_last_live_frame_equals_a_whole_develop_with_the_frozen_fit`.
2. **A landing frame redraws the live view alone** (`notify_live`, the call the animation ticker
   already made), as `pan_to` draws the viewer alone. Nothing outside the live view reads what
   a frame changes (the frame, the rows shown, the bursts).
3. **A refresh cap** (`LIVE_REFRESH`): at most one live frame per interval, bands arriving
   meanwhile wait for the next one. It equals the session's band interval (100 ms), so nothing
   changes yet; the performance profile (#352) is to set it to about 250 ms on 4 or fewer cores.
   `EffectsRate` does not govern this: it paces the effect animation, not development.

## Measured

| Run | `workspace_renders` / frame | `region_renders` / frame | Process CPU | Mean ms / p95 ms |
| --- | --- | --- | --- | --- |
| 10 s, animations off, before | 0.16 | 0.32 | 28.2 / 30.1 / 31.2 % | 2.28-2.36 / 21-27 |
| 10 s, animations off, after | 0.16 | **0.22** | 30.9 / 29.6 / 30.5 % | 2.14-2.23 / 21-24 |
| 10 s, animations on, before | 0.61-0.62 | 0.32 | 31.6 / 35.5 / 36.7 % | 3.37-3.50 / 23-25 |
| 10 s, animations on, after | 0.62 | **0.22** | 36.0 / 35.5 / 35.2 % | 3.30-3.36 / 21-22 |
| 50 s, animations off, before | 0.18 | 0.37 | 31.7 / 32.2 % | 2.88-2.90 / 42-43 |
| 50 s, animations off, after | 0.18 | **0.25** | 31.7 / 32.0 % | 2.55 / 36-37 |

`sample`, 10 s from 15 s into the scan (main thread and workers together, 1 ms samples; folding
bands into the buffer, 31 samples either way, is not counted as development):

| | Busy samples | In live development | In the fit |
| --- | --- | --- | --- |
| Before | 1883 (about 19 % of a core) | 960 | 928 |
| After | 988 (about 10 % of a core) | 17 | 13 |

Live development, which grew with every row received, now costs next to nothing for the rest of
the scan. The bench's process CPU over its whole run did not move within the noise; it
also counts the simulator, the start of the preview (the slowest frame, about 650 ms, is there)
and the drawing, which this change does not touch.

## Left

- **`Workspace` still renders about once per band**, and the panels and filmstrip with it
  (`region_renders` 0.22): each band comes with an `Event::Progress`, whose percentage, bar,
  Scan button text, filmstrip cell and tasks drawer are all drawn from `Workspace`. Narrowing
  that needs the progress readouts in views of their own, or the regions not observing
  `Workspace` for progress alone. Candidate follow-up.
- `workspace_renders` with animations on (0.62) is the effect ticker (30 or 60 fps by
  `EffectsRate`), unchanged here; #347 covers repeating animations.
- A frame still converts the whole live image to the screen (`ViewColor::to_screen`, a
  1024 px image) and uploads it; `sample` shows the conversion at about 2 % of a core
  (`TetrahedralInterp16`). Converting only new rows would need the screen buffer kept in viewer
  orientation; not worth it at this size.
