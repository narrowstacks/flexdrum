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

## Left (candidate follow-up issues)

- **Prefetch a ring of tiles past the viewport.** No tile was missing in view in any run here,
  but the harness draws at 1x with a small crop scan; at 2x a viewport needs four times the
  tiles, and a fast pan into a big scan may show the scaled view before tiles land. Value:
  medium, only if a 2x measurement shows holes; `bench` already counts them.
- **Spread tile uploads over frames.** A tile job lands up to 8 tiles (about 1 MB each, more with
  overlays) in one frame, and each is uploaded to the atlas when first painted. Not visible in
  these runs (tile jobs at 0.02 a frame); worth measuring with a long one-way pan on a full-size
  scan at 2x. Value: low to medium.
- **Keep `Workspace` from rendering on every frame.** On upstream GPUI the root holds `Workspace`
  uncached, so it renders every frame (toolbar, status bar, input syncs). That is now most of a
  pan frame's 0.9 ms. Caching it needs the root to hold it as a cached view and every
  `Workspace` change to notify properly. Value: low (under 1 ms a frame).
- **Measure at 2x.** The offscreen harness window comes up at 1x on this machine, so the 2x
  numbers above are geometric (unit test), not drawn frames. A harness option for the scale
  factor would let `bench` see the 2x case directly. Value: medium, for future perf work.
- **Pointer events vs display refresh.** Each pointer move sets the pan and the next frame draws
  the latest; nothing is drawn per event, so there is no backlog. Not a cause here.
