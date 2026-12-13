# Dragging a crop (2026-12-13)

Moving or resizing a crop's box ran below 50 fps on a Linux machine with an RTX 3070 Ti. This
note records what a crop drag did each frame, what changed and what is left.

## Method

`flexdrum-uitest` `bench`, release build, upstream GPUI, offscreen window, scale 2, 60 Hz pacing,
`FLEXDRUM_BENCH_NATURAL=1`. The script is `tools/bench/crop.txt`: a simulator preview with one
crop, then three; `drag-id crop-handle-e 60` (and `crop-handle-se 40`) holds a handle and sweeps
the pointer back and forth, so every frame resizes the crop. The numbers are main-thread CPU for
the input and the draw of a frame; GPU time is not in them. 3 runs of each build, alternating, in
a cloud container (Linux, software GPU) with no other load.

## What a crop drag did each frame

- Every pointer move called `cx.notify()` on `Workspace`, so the inspector and
  the filmstrip were built again on every move (2 region renders a frame), not only the viewer.
- The filmstrip's cell for the dragged crop made a new picture (`render::crop_thumbnail`) on every
  frame: its cache key holds the crop's rectangle. Each one is a new GPUI image, uploaded to the
  GPU when painted and freed a frame later (0.74 to 1.00 images a frame).
- The inspector set the six crop fields again (`sync_crop_inputs`) and counted the crop's
  histogram again (`histogram_data`, keyed by the rectangle too).

Per frame on the simulator preview (334 x 600) the filmstrip build cost about 0.45 ms (0.4 ms of
it the picture), the inspector about 0.45 ms (0.15 ms of it the histogram), and the layout and
paint of both regions most of the rest. The cost of the picture is fixed (220 px); the histogram
grows with the crop's size in preview pixels.

## Changed

During a crop move or resize the viewer draws on every pointer move. The other regions draw on
the first move; then the filmstrip and the inspector take turns, 50 ms apart, so each shows the
crop 10 times a second and no frame draws both (`crop_entry::DragRefresh`,
`Workspace::notify_crop_drag`). The crop fields fill on the inspector's turns. Everything draws
when the button comes up. Drawing a new crop draws the viewer alone: nothing else shows it until
it is made.

Main-thread ms per frame, 3 runs of each build alternating (main at #537, then this change):

| Scenario | Median, before | Median, after | p95, before | p95, after | Region renders / frame | Images / frame |
| --- | --- | --- | --- | --- | --- | --- |
| Resize, 1 crop | 3.87 / 3.74 / 3.80 | 1.68 / 2.06 / 1.70 | 4.63 / 4.26 / 4.53 | 4.08 / 4.65 / 4.15 | 2.00 -> 0.42 | 0.86 -> 0.13 |
| Corner, 1 crop | 3.97 / 3.66 / 3.49 | 1.66 / 2.01 / 1.76 | 4.48 / 4.09 / 3.92 | 4.05 / 4.49 / 4.23 | 2.00 -> 0.43 | 1.00 -> 0.14 |
| Resize, 3 crops | 4.13 / 5.44 / 5.48 | 2.13 / 2.28 / 2.59 | 4.71 / 6.58 / 5.80 | 4.77 / 4.92 / 5.79 | 2.00 -> 0.43 | 1.00 -> 0.14 |

Against the UI budget of 6 ms a frame: every run's p95 is now under it; the slowest single frame
of a run was 4.3 to 7.5 ms (before: 4.5 to 8.5 ms). A first version that drew the filmstrip and
the inspector on the same frame, 10 times a second, had a p95 of 7 to 9 ms: those frames cost
more than a frame did before.

## Left

- Even before the change the harness's frames took 4 to 5.5 ms of main-thread CPU, which does
  not explain under 50 fps (20 ms a frame). The slow frames on the reporting machine may be in GPU
  submission or presentation on Linux (Wayland, NVIDIA), which the offscreen harness does not
  measure. The performance overlay (Settings > Developer) on that machine during a drag would
  tell main-thread build time from the rest.
- `Workspace` still renders every frame on upstream GPUI (the root view holds it uncached), as for
  a pan (see [panning.md](panning.md)).
- The floating histogram (inspector closed) is in the viewer region, so it still counts on every
  frame of a drag.
