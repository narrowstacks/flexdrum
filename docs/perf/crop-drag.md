# Dragging a crop (2026-12-13)

Moving or resizing a crop's box ran below 50 fps on a Linux machine with an RTX 3070 Ti. This
note records what a crop drag did each frame, what changed and what is left.

## Method

`flexdrum-uitest` `bench`, release build, upstream GPUI, offscreen window, scale 2, 60 Hz pacing,
`FLEXDRUM_BENCH_NATURAL=1`. The script is `tools/bench/crop.txt`: a simulator preview with one
crop, then three; `drag-id crop-handle-e 60` (and `crop-handle-se 40`) holds a handle and sweeps
the pointer back and forth, so every frame resizes the crop. The numbers are main-thread CPU for
the input and the draw of a frame; GPU time is not in them. 3 runs of each build, alternating, in
a cloud container with no other load.

## What a crop drag did each frame

- Every pointer move called `cx.notify()` on `Workspace`, so the left panel, the inspector and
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

During a crop move or resize the viewer draws on every pointer move; the other regions draw on
the first move and then once per 100 ms (`crop_entry::DragRefresh`, `Workspace::notify_crop_drag`),
and in full when the button comes up. The crop fields fill only on those draws. Drawing a new crop
draws the viewer alone: nothing else shows it until it is made.

| Scenario | Median ms, before (3 runs) | Median ms, after (3 runs) | Mean ms, before / after | Region renders / frame | Images / frame |
| --- | --- | --- | --- | --- | --- |
| Resize, 1 crop | 4.57 / 5.46 / 5.58 | 3.01 / 3.23 / 3.24 | 4.60-5.40 / 3.80-3.96 | 2.00 -> 0.44 | 0.74 -> 0.13 |
| Corner, 1 crop | 4.53 / 6.12 / 5.92 | 2.98 / 3.39 / 3.36 | 4.47-6.13 / 3.77-4.17 | 2.00 -> 0.47 | 1.00 -> 0.16 |
| Resize, 3 crops | 5.09 / 7.30 / 6.51 | 3.26 / 3.59 / 3.50 | 5.01-7.02 / 4.11-4.62 | 2.00 -> 0.47 | 1.00 -> 0.16 |

The p95 rises (5.1-8.3 ms before, 7.1-8.9 ms after): the frames that also draw the other regions
cost about what every frame cost before, and they are now 10 a second instead of 60.

## Left

- Even before the change the harness's frames took 5 to 7 ms of main-thread CPU, which does not
  explain under 50 fps (20 ms a frame). The slow frames on the reporting machine may be in GPU
  submission or presentation on Linux (Wayland, NVIDIA), which the offscreen harness does not
  measure. The performance overlay (Settings > Developer) on that machine during a drag would
  tell main-thread build time from the rest.
- `Workspace` still renders every frame on upstream GPUI (the root view holds it uncached), as for
  a pan (see [panning.md](panning.md)).
- The floating histogram (inspector closed) is in the viewer region, so it still counts on every
  frame of a drag.
