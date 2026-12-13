# Frame budget follow-ups (2026-12-13)

After the redraw audit (#538, #539, #542, #543, #544) the first benchmarks on a Mac showed several
viewer gestures still near or over the 6 ms budget. This note records where their time went, the
change made, and a measuring pitfall found on the way.

## Method

`flexdrum-uitest` `bench`, release build, upstream GPUI, `--scale 2`, `FLEXDRUM_BENCH_NATURAL=1`,
on an Apple Silicon Mac with no other load. Scripts: `tools/bench/crop.txt`,
`tools/bench/viewer.txt` (wheel zoom, before/after split, densitometer hover and area drag,
Settings sheet scroll) and `tools/bench/dust.txt` (dust brush hover and stroke). 3 alternating
runs of each build. Main here is main at #541 with this branch's harness, so both builds
understand `FLEXDRUM_BENCH_SPIN`.

## The CPU clock skews the numbers

A frame of these gestures takes 0.5 ms of main-thread CPU at full clock. Between frames the
harness sleeps, and with the thread idle 97% of the time the Mac lowers its clock (or moves the
thread to an efficiency core). The same frame then takes 3 to 4 ms, in bursts on a cycle of about
a second: with `FLEXDRUM_BENCH_FRAMES=1` a crop drag reads 0.7 ms for 30 frames, ramps to 4 ms,
holds for 25 frames and drops back, with the same renders in every frame and whatever the drag's
size. The p95 of a crop drag (6.3 to 8 ms) is those bursts plus the inspector's turns.

`FLEXDRUM_BENCH_SPIN=1` waits for the next frame busy instead of asleep, so the clock stays up.
Compare builds with it; report the sleeping numbers too, since the app idles between frames the
same way and a user's machine may run at the lower clock.

The Settings sheet scroll first read 6.2 to 6.5 ms median on main: the script scrolled before the
sheet had drawn. `viewer.txt` now waits for it (`expect-visible pref-pane-developer`).

## Where a viewer-only frame went

Profile (`sample`) of a densitometer hover on main: input dispatch 9%, the root's layout 14%,
prepaint 45% (the viewer region's render, layout and prepaint 39%), paint 20%. The app's own
render code is a small part; most is GPUI laying out and painting elements.

On upstream GPUI a view that draws again redraws its ancestors, so every viewer-only frame
renders `Workspace`, and with it everything `Workspace` builds itself rather than through a
cached view: the toolbar (its buttons, tooltips and shortcut hints) and the status bar. Each hover or
drag frame built and laid out both again.

GPUI calls every mouse listener in the window for each mouse event; that is about 40% of a frame
of the crop drag. Not changed here.

## Changed

The toolbar and the status bar are cached views of their own (`regions::Part::Toolbar`,
`Part::StatusBar`), laid out at their fixed heights (34 pt, twice that under the Windows and Linux
menu row; 23 pt). They observe `Workspace` like the other regions, so a `Workspace` notification
draws them; a viewer-only frame reuses them. Laid out as a root, a bar would take its content's
width, so each is stretched in a column. The toolbar is not counted as a region render.

Main-thread ms per frame, median, 3 runs:

| Bench | Sleeping, main | Sleeping, this | Spinning, main | Spinning, this |
| --- | --- | --- | --- | --- |
| Wheel zoom | 3.94 / 4.32 / 4.19 | 3.37 / 3.38 / 3.31 | 0.53 / 0.53 / 0.53 | 0.40 / 0.41 / 0.41 |
| Split drag | 4.24 / 4.37 / 4.42 | 3.38 / 3.33 / 3.58 | 0.53 / 0.54 / 0.53 | 0.41 / 0.41 / 0.41 |
| Densitometer hover | 4.69 / 4.72 / 4.89 | 3.83 / 3.69 / 3.72 | 0.56 / 0.56 / 0.56 | 0.43 / 0.43 / 0.43 |
| Densitometer area | 4.46 / 4.62 / 4.56 | 3.76 / 3.66 / 3.66 | 0.55 / 0.56 / 0.56 | 0.44 / 0.43 / 0.43 |
| Dust brush hover | 3.81 / 3.89 / 3.77 | 2.88 / 2.83 / 2.85 | 0.46 / 0.47 / 0.46 | 0.33 / 0.33 / 0.34 |
| Dust brush stroke | 4.31 / 4.19 / 4.30 | 3.19 / 3.27 / 3.35 | 0.56 / 0.55 / 0.55 | 0.40 / 0.41 / 0.43 |
| Settings sheet scroll | 6.61 / 6.47 / 6.37 | 6.10 / 6.17 / 6.18 | 0.94 / 0.94 / 0.93 | 0.80 / 0.79 / 0.80 |
| Crop resize, 1 crop | 1.75 / 1.89 / 2.07 | 1.75 / 1.90 / 1.87 | 0.66 / 0.61 / 0.61 | 0.53 / 0.51 / 0.49 |
| Crop resize, 3 crops | 1.73 / 1.82 / 1.78 | 1.96 / 1.92 / 1.65 | 0.67 / 0.80 / 0.72 | 0.56 / 0.56 / 0.55 |

p95, same runs:

| Bench | Sleeping, main | Sleeping, this | Spinning, main | Spinning, this |
| --- | --- | --- | --- | --- |
| Wheel zoom | 5.36 / 5.22 / 5.27 | 4.23 / 4.34 / 4.32 | 0.68 / 0.77 / 0.73 | 0.61 / 0.61 / 0.58 |
| Split drag | 5.49 / 5.45 / 5.46 | 4.37 / 4.28 / 4.35 | 0.67 / 0.68 / 0.69 | 0.67 / 0.51 / 0.54 |
| Densitometer hover | 5.94 / 5.70 / 6.21 | 4.75 / 4.68 / 4.68 | 0.71 / 0.72 / 0.74 | 0.62 / 0.56 / 0.58 |
| Densitometer area | 5.76 / 5.61 / 5.71 | 4.62 / 4.46 / 4.54 | 0.73 / 0.94 / 0.71 | 0.61 / 0.61 / 0.55 |
| Dust brush hover | 4.85 / 4.74 / 4.59 | 3.44 / 3.50 / 3.59 | 0.58 / 0.87 / 0.60 | 0.44 / 0.44 / 0.54 |
| Dust brush stroke | 5.45 / 5.47 / 5.61 | 4.20 / 4.26 / 4.11 | 0.98 / 0.71 / 0.72 | 0.49 / 0.50 / 0.57 |
| Settings sheet scroll | 8.67 / 8.68 / 8.79 | 8.09 / 7.79 / 7.74 | 1.15 / 1.20 / 1.11 | 1.02 / 1.04 / 1.11 |
| Crop resize, 1 crop | 7.42 / 7.75 / 7.18 | 7.55 / 6.34 / 7.08 | 1.70 / 1.68 / 1.69 | 1.68 / 1.60 / 1.58 |
| Crop resize, 3 crops | 7.42 / 7.33 / 7.12 | 7.63 / 7.96 / 7.82 | 1.88 / 1.97 / 1.90 | 1.76 / 1.76 / 1.80 |

Viewer-only frames are 20 to 30% cheaper. The crop drag's sleeping p95 does not move: it is the
clock bursts above. At full clock the inspector's turn during a crop drag costs about 1.2 ms
(spinning p95 1.7 ms against 0.6 ms with the inspector hidden).

## Left

- The Settings sheet scroll is over budget at the low clock (p95 about 8 ms) and the viewer
  draws again on each of its frames (`viewer_renders=1.00`) though nothing in it changes.
- Mouse dispatch: GPUI runs every mouse listener in the window per event, about 40% of a crop
  drag frame. Fewer listeners (hover styles, tooltips) in the always-drawn parts would cut it.
- The Scan footer and the drawer are still drawn with every `Workspace` render; the footer could
  be cached if its height were fixed.
