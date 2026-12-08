# Panning the viewer (2026-12-07)

Dragging the zoomed-in picture looked jittery at every zoom. This note records what a pan costs,
what made it jitter, what was fixed and what is left.

## Method

`flexdrum-uitest` `bench`, release build, upstream GPUI (the app's default backend), 1440x900
offscreen window, 60 Hz pacing, `FLEXDRUM_BENCH_NATURAL=1` (the window draws only when dirty, as
the app does). The script is `tools/bench/pan.txt`: a simulator scan (4771 x 5384) at twice the
fit (no tiles), at 100 % and at 200 % with the highlight clipping overlay on its tiles.

- `drag-id viewer-card 400` holds the viewer's middle and sweeps the pointer 400 points either
  way in sub-point steps, 300 frames.
- `sweep-id viewer-card DX DY` pans one way, 60 frames, into parts not seen yet.

`bench` now prints a second line per run (counters in `crates/flexdrum/src/perf.rs`, relaxed
atomics that are always on; the performance overlay in Settings > Developer shows them too, see
[../developer-options.md](../developer-options.md)):

- renders per frame of `Workspace`, of the regions other than the viewer, and of the viewer;
- tile jobs started and GPUI images made per frame (each image is uploaded when first painted);
- frames in which the picture's or a tile's drawn size changed (a pan should move them whole);
- frames with a tile in view missing (the scaled view showing through).

All numbers below were measured holding the build lock (no other agent building or testing),
3 alternating runs of each build back to back. The machine's load average was still 6 to 8 from
earlier work; one run right after a build read 4.6 ms a frame for the fixed build and was not
repeatable (0.9 ms in the 3 runs after), so single runs are not to be trusted.

## What a pan does each frame

Before:

- Every pointer move of a drag (and every trackpad scroll that pans) called `cx.notify()` on
  `Workspace`. Each region view observes `Workspace`, so the left panel, the right panel and the
  filmstrip were built again on every move, not just the viewer: 2 region renders a frame on
  top of the viewer's.
- `Workspace` itself renders every frame on upstream GPUI either way: the root view
  (`gpui_kit::base::Root`) holds it uncached. It costs little here.
- Tile requests, GPU uploads, overlays, the histogram and the navigator did no extra work on a
  pan: tiles are full-resolution pixels kept per render key (zooming keeps them), each
  `RenderImage` is uploaded once and reused from the atlas, the histogram is cached, and the
  navigator's picture is made with the render. Tile jobs ran at 0.00 to 0.02 a frame and
  images at 0.00 to 0.05.
- The picture's position was `MARGIN + (viewer - w) / 2 + pan`: any fraction of a point. GPUI
  snaps each edge of a box to device pixels on its own, so the picture's drawn width is
  `round(x + w) - round(x)`, which changes by a pixel as the fraction of `x` changes. #171 snaps
  each tile's edges the same way, so every tile stretched and shrank by a device pixel back and
  forth as the pan moved, and the scaled view's resampling phase moved with it. That is the
  jitter seen "at all zoom levels", and it is worse at 2x than at 1x.

The main thread is not the bottleneck on this machine: a pan frame costs about 1.3 ms of
main-thread CPU before any fix, far under the 16.7 ms budget, and no tile was ever missing in
view.

## Fixed

1. **The image's origin is on a device pixel when zoomed in** (`Workspace::image_rect`,
   `tiles::snap`). A pan then moves the picture and every tile by whole device pixels, so their
   snapped edges keep their sizes. Fitted (where nothing pans) the origin is left as it was, so
   crops drawn on the fitted picture measure the same as before.
2. **A pan draws only the viewer region** (`Workspace::pan_to`, `notify_viewer`). Drag pans,
   trackpad pans, the navigator and tile jobs landing notify the viewer's region view instead of
   `Workspace`. The viewer region also frees unused image textures as it draws, since on GPUI
   Fast `Workspace` may not draw during a pan, and `pan_to` asks for tiles itself for the same
   reason.

| Scenario | Before: ms mean (3 runs) | After: ms mean (3 runs) | Region renders / frame | Resized frames |
| --- | --- | --- | --- | --- |
| Pan, 2x fit, no tiles | 1.34 / 1.28 / 1.24 | 0.90 / 1.19 / 0.86 | 2.00 -> 0.00 | 0 -> 0 |
| Pan, 100 %, tiles | 1.32 / 1.57 / 1.28 | 0.91 / 1.01 / 0.89 | 2.01 -> 0.00 | 12 -> 0 |
| One-way pan, 100 % | 1.26 / 1.31 / 1.50 | 0.97 / 0.91 / 0.89 | 2.03 -> 0.00 | 0 -> 0 |
| Pan, 200 % + clipping overlay | 1.25 / 1.47 / 1.38 | 1.01 / 1.01 / 0.90 | 2.01 -> 0.00 | 0 -> 0 |
| One-way pan, 200 % + overlay | 1.18 / 1.77 / 1.22 | 0.89 / 0.87 / 0.89 | 2.00 -> 0.00 | 0 -> 0 |

Main-thread CPU per pan frame drops by about 30 %, and process CPU from about 10.5 % to 8 %.
p95 was 1.3 to 3.5 ms before and 1.0 to 2.2 ms after.

The offscreen window draws at 1x, where only the 100 % pan showed resized frames (12 of 300).
The device-pixel case is covered by the unit test `a_pan_from_a_snapped_origin_keeps_every_size`
in `crates/flexdrum/src/tiles.rs`: over 200 sub-pixel pan steps, without the snap the picture or
a tile changes size on 148 steps at 1x, 179 at 1.5x and 199 at 2x; with it, on none.

`tests/ui/zoom-navigator.txt` checks both fixes in the harness: after a fractional trackpad pan
no region other than the viewer rendered (`work-mark`, `expect-work regions 0`) and the picture
kept its size (`expect-sizes-same viewer-image`). The full UI suite passes with
`FLEXDRUM_UITEST_CHECK_STALE=1`, so no region is left stale by drawing the viewer alone.

## Follow-ups (#177): 2x, the tile ring, uploads, `Workspace`

`flexdrum-uitest --scale 2` now lays the window out for a 2x screen (`Window::set_scale_factor`;
the GPU still draws into the screen's own surface, so screenshots of a `--scale 2` run are not
of the whole window). `tools/bench/pan.txt` has two more runs, `pan-4fit` and `sweep-4fit`, at
four times the fit: still the scaled view on a 1x screen, but tiles on a 2x one. At the same
zoom percent a 2x screen wants the same tiles as a 1x one (100 % is a scan pixel a point); what
it changes is that tiles start at half the zoom, where a viewport holds far more of them: 70
tiles in view at four times the fit, against 6 at 100 % on a 1x screen.

`bench` also prints the slowest frame, `tiles_late` (tiles in view sent to a worker: the app
shows the scaled view there until the job lands) and the frames over 16.7 ms of wall time. The
harness's test dispatcher runs background tasks to the end inside the frame that started them,
so no tile is ever missing in view there (the old counter always read 0); a tile job shows up
as `tiles_late` and as a slow frame instead.

Measured as above (release, upstream GPUI, 1440x900, `FLEXDRUM_BENCH_NATURAL=1`), 3 runs of
each build alternating, under a load average of 20 to 60 from other agents' builds, so the
millisecond figures are noisier than the counts; the counts were the same in every run.

| Scenario | Scale | Tiles late, before -> after | Tile jobs / frame | Slowest frame, ms (CPU) | Mean ms (CPU), before / after |
| --- | --- | --- | --- | --- | --- |
| Pan, 100 % | 1x | 2 -> 0 | 0.00 | 3.7-6.2 / 4.6-6.1 | 2.27 / 2.03 |
| One-way pan, 100 % | 1x | 3 -> 0 | 0.02 | 6.1-6.8 / 3.4-5.9 | 2.43 / 1.73 |
| Pan, 200 % + overlay | 1x | 2 -> 0 | 0.00 | 3.9-5.5 / 3.0-5.5 | 2.39 / 2.14 |
| Pan, 200 % + overlay | 2x | 2 -> 0 | 0.00 | 5.2-10.5 / 4.9-6.2 | 2.71 / 2.45 |
| One-way pan, 4x fit | 2x | 20 -> 0 | 0.07 -> 0.03 | 9.0-11.1 / 10.7-11.2 | 1.95 / 1.89 |
| Pan, 4x fit | 2x | 0 -> 0 | 0.00 | 3.1-3.5 / 3.1-3.3 | 2.61 / 2.19 |

The other runs (the scaled view at twice the fit, the one-way pan at 200 %, everything else at
2x) lose no tiles either way and cost the same within the noise (means 1.5 to 2.5 ms).

1. **The 2x run showed missing tiles, so tiles one past the view are rendered ahead**
   (`tiles::ring_tiles`, `Workspace::tiles_with_ring`). Once every tile in view is ready, the
   tile jobs go on to the ring of tiles just outside it, nearest the center first, and a landing
   keeps those too. A one-way pan at 2x sent 20 tiles in view to a worker before (each a hole
   for as long as its job takes, about 20 to 50 ms here); with the ring it sends none, and needs
   half the jobs during the pan because the ring was ready before it started. The cost is the
   ring's tiles rendered while the view is still (about 38 more at four times the fit at 2x,
   about 1 MB each, within the 96 kept). In the app the jobs run on workers, so a pan faster
   than a tile per job can still outrun the ring; the harness cannot show that (it lands every
   job at once).
2. **Spreading uploads over frames: not done.** A frame that lands a job and paints its tiles
   for the first time costs 9 to 13 ms of main-thread CPU at 2x (the median frame is about
   2.4 ms); the job itself runs on worker threads, so most of that is uploading up to 8 new
   images of about 1 MB to the atlas as they are painted. That is still under the 16.7 ms frame,
   on a machine under heavy load, and with the ring such frames are half as many during a pan
   (one or two in a 60-frame sweep). Holding tiles back to upload them over several frames
   would leave the scaled view showing for longer, which is what the ring just fixed. Worth
   another look if a slower machine shows those frames over budget.
3. **`Workspace` still renders every frame: not done.** Each pan frame renders `Workspace` once
   (`workspace_renders=1.00`). Stopping that needs the root (`gpui_kit::base::Root`) to hold it
   as a cached view and every `Workspace` change to notify properly, across `panels.rs` and the
   workspace module; a pan frame's whole main-thread cost is 2 to 2.5 ms here, so the gain is
   under a millisecond of a 16.7 ms frame.

## Left (candidate follow-up issues)

- **Spread tile uploads over frames.** Measured in #177 (above): a landing frame is 9 to 13 ms
  at 2x, under budget here. Value: low, unless a slower machine shows it over 16.7 ms.
- **Keep `Workspace` from rendering on every frame.** See #177 (above). Value: low (under 1 ms
  a frame).
- **Pointer events vs display refresh.** Each pointer move sets the pan and the next frame draws
  the latest; nothing is drawn per event, so there is no backlog. Not a cause here.
