# GPUI Fast vs upstream GPUI (2026-12-05)

gpui-kit 0.10 on `gpui-pre` 0.3.12 against its `gpui-fast` feature (gpui-fast 0.1.17). Built
with `--features gpui-fast`; the lockfile pins wgpu 30.0.1, which gpui-fast-wgpu requires.

## Method

`flexdrum-uitest` `bench` command, release build, 1440x900 offscreen window, 60 Hz pacing,
3 alternating runs per backend. `FLEXDRUM_BENCH_NATURAL=1` lets the platform frame callback
draw only when the window is dirty, as the real app does. Main-thread CPU per frame covers
input dispatch, render, layout and paint. Process CPU: 100% = one core.

```sh
cargo build --release -p flexdrum --features "ui-test gpui-fast" --bin flexdrum-uitest
FLEXDRUM_BENCH_NATURAL=1 target/release/flexdrum-uitest bench.txt
```

| Scenario | Upstream mean / p95 ms, CPU | GPUI Fast mean / p95 ms, CPU | Mean |
| --- | --- | --- | --- |
| Scroll holder list, 8 pt/frame | 7.42 / 9.28, 45% | 6.77 / 9.10, 41% | -9% |
| Scroll right panel, 8 pt/frame | 7.30 / 12.27, 44% | 7.08 / 9.31, 43% | -3% |
| Hover sweep, holder list | 4.42 / 13.87, 27% | 3.49 / 10.55, 21% | -21% |
| Hover sweep, right panel | 3.39 / 13.44, 21% | 2.68 / 10.39, 16% | -21% |
| Drag exposure slider | 27.1 / 35.2, 238% | 25.3 / 32.9, 247% | -7% |
| Idle, live preview | ~0 | ~0 | - |

Forcing a draw every frame (no `FLEXDRUM_BENCH_NATURAL`) shows what retention can do when the
`Workspace` entity did not change: 7.4 ms upstream vs 1.2 ms on GPUI Fast. With
`GPUI_VIEW_RETENTION=0` GPUI Fast is back to 6.9 ms, so nearly all of its gain is retained views.

## Why the gain is small here

Almost the whole UI is one view, `Workspace` (`impl Render` in `workspace/panels.rs`). Any
notify, or any scroll of a panel whose scroll state it reads, rebuilds all of it, so retention
has nothing to skip. Splitting the sidebar, right panel, filmstrip and viewer into their own
entities would let GPUI Fast reuse the untouched ones (and upstream's `.cached()` views too).

The exposure drag spends ~25 ms of main-thread time a frame on both backends, so it drops
frames no matter which GPUI is used; that work is in the app, not in GPUI.

## After splitting Workspace into region views (2026-12-06)

`workspace/regions.rs` draws the left panel, right panel, viewer, filmstrip and library as cached
views of their own (state stays on `Workspace`). Same method, 3 alternating runs of all four
builds in one session; mean main-thread ms per frame and process CPU:

| Scenario | Upstream, one view | GPUI Fast, one view | Upstream, split | GPUI Fast, split |
| --- | --- | --- | --- | --- |
| Scroll holder list | 7.34, 44% | 6.02, 36% | 4.63, 28% | 2.83, 17% |
| Scroll right panel | 7.06, 42% | 6.54, 39% | 7.02, 42% | 5.32, 32% |
| Hover sweep, holder list | 4.04, 24% | 3.05, 18% | 2.03, 12% | 1.38, 8% |
| Hover sweep, right panel | 3.32, 20% | 2.52, 15% | 2.58, 16% | 1.88, 11% |
| Drag exposure slider | 27.1, 242% | 25.3, 246% | 26.2, 241% | 25.3, 246% |

GPUI Fast on the split build costs 25% to 66% less than upstream on the one-view build for
scrolling and hovering. The exposure drag does not move: every slider event notifies
`Workspace`, which every region reads, and the frame cost is dominated by the new image's
texture upload (see issues #15 and #18).

Stale frames are checked with `FLEXDRUM_UITEST_CHECK_STALE=1`: after every script command the
harness compares the frame drawn from the last one with a full redraw. All 29 UI scripts pass it
on both backends. GPUI Fast holds hover still for 100 ms after a wheel event (its
`hover_freeze`), so the check waits that out after `scroll`.

## Half-size draft while a slider is dragged (2026-12-06, issue #15)

While a slider is dragged the viewer renders a copy of the view at half of `VIEW_SIDE`
(`render::ViewCache`), drawn scaled up in the same place; letting go renders at full size again.
`bench drag-exposure 300 drag-id slider-exp 60` on the simulator's preview (view 1335x2400, draft
667x1200), upstream GPUI, release build, `FLEXDRUM_BENCH_NATURAL=1`, 3 alternating runs of each
build back to back on a machine busy with other builds:

| Build | Mean ms | Median ms | p95 ms | Process CPU | Wall s (5.0 = no frame over budget) |
| --- | --- | --- | --- | --- | --- |
| Full-size renders | 21.2 / 19.8 / 21.4 | 31.4 / 31.3 / 31.9 | 48.6 / 37.7 / 41.6 | 214-226% | 9.2-10.5 |
| Half-size draft | 7.4 / 9.2 / 8.8 | 10.6 / 11.3 / 11.2 | 13.0 / 18.0 / 17.3 | 137-149% | 5.0-5.1 |

## Checked again before making GPUI Fast the default (2026-12-15)

gpui-kit 1.0, gpui-pre 0.3.x against gpui-fast 0.1.23. `tools/bench/viewer.txt`, release
builds, `FLEXDRUM_BENCH_NATURAL=1 --scale 2`, 2 alternating runs of each build in one cloud
container (lavapipe). Median main-thread ms per frame (p95), process CPU:

| Scenario | Upstream | GPUI Fast |
| --- | --- | --- |
| Wheel zoom | 1.28-1.39 (1.94-2.05), 14% | 1.59-1.68 (2.08-2.67), 14-16% |
| Split drag | 1.40-1.51 (2.06-2.12), 12% | 3.49-3.64 (4.18-5.32), 24-26% |
| Densitometer hover | 1.47-1.50 (2.00-2.05), 12% | 3.51-3.67 (4.51-5.48), 25-26% |
| Densitometer area drag | 1.30-1.53 (1.62-2.04), 11-12% | 3.43-3.61 (4.15-4.25), 24-25% |
| Settings scroll | 2.29-2.36 (2.67-3.01), 17% | 3.05-3.08 (3.73-4.24), 22-23% |

On a Mac mini (M4, 16 GB, macOS 27.3), same script, 3 alternating runs each, median ms (p95)
ranges and process CPU:

| Scenario | Upstream | GPUI Fast |
| --- | --- | --- |
| Wheel zoom | 3.31-3.45 (4.08-4.18), 27-28% | 3.66-3.96 (4.55-4.81), 29-31% |
| Split drag | 3.40-3.69 (4.20-4.43), 25-27% | 4.04-4.77 (5.23-5.99), 27-31% |
| Densitometer hover | 3.69-3.75 (4.44-4.57), 26-28% | 4.28-4.93 (5.72-6.25), 30-32% |
| Densitometer area drag | 3.55-3.68 (4.35-4.48), 25-27% | 4.21-4.59 (5.73-5.97), 28-30% |
| Settings scroll | 4.66-5.25 (5.91-6.51), 32-37% | 4.15-4.56 (5.38-5.88), 28-29% |

GPUI Fast is 13% to 25% slower there, except Settings scroll (11% faster). In the three
scenarios it loses most, it logs `region_renders=1.00` a frame where upstream logs 0.00: a
region that upstream keeps cached is built again every frame on GPUI Fast.

The gain measured on 2026-12-06 is gone: since then the viewer, live view and sheets redraw on
their own (`notify_viewer`, cached regions, `LiveView`), so upstream already skips what GPUI
Fast's retention skipped, and GPUI Fast's own bookkeeping now costs more than it saves (2 to
2.5 times upstream for viewer gestures). Upstream stays the default.

GPUI Fast also failed 20 UI scripts (and on the Mac, all three checked: histogram, library,
tone-tools) under `FLEXDRUM_UITEST_CHECK_STALE=1` that upstream passes:
after a click moves the selection from one tab or segment to its neighbor, the one that was
selected keeps its hover color until the pointer moves again. Neither `GPUI_VIEW_RETENTION=0`
nor `GPUI_SCROLL_LAYERS=0` changes that.

Both backends ask for the same GPU (Metal; Direct3D 11 at feature level 10.1 or WARP; wgpu with
downlevel limits), so older machines are no reason either way. gpui-kit picks the backend at
compile time, so one build cannot fall back to the other at run time; GPUI Fast's newer paths
can be turned off with `GPUI_VIEW_RETENTION=0`, `GPUI_SCROLL_LAYERS=0` and
`GPUI_DISABLE_DIRECT_COMPOSITION=1`.
