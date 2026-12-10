# Zoom and pan

Status: done (follow-ups listed) | Size: M | Group: UI and workflow
Depends on: preview-cache (tiles), unsharp-mask and dust-and-scratch-removal need 100 % views

Implemented (2026-12-05): zoom in/out/fit/100 %, Cmd-scroll zoom, pan with Alt-drag or middle-drag, before/after split view (with histogram-and-before-after).

Implemented (2026-12-06, #93): full-resolution tiles past the view's resolution, the navigator,
double-click fit/100 %, mouse-wheel and pinch zoom about the pointer, the preview resolution hint.

Implemented (2026-12-06, #119): the clipping, dust mask and before/after overlays come from tiles
too.

## Goal

Inspect previews and full-resolution scans at any zoom, with smooth pan, 100 % view for judging
sharpness, grain and dust, and a loupe for focus checks.

## Background

- Implementation: actions `ZoomIn`, `ZoomOut`, `ZoomFit`, `ZoomActual`; pan state in
  `workspace/mod.rs`; drawing in the `viewer` module.
- The app renders a downscaled `view` (`render::VIEW_SIDE`); 100 % of a 7992 px scan needs
  rendering from the full image.

## Done

- Tiles: when the screen shows more pixels than the view has (`tiles::wants_tiles`, HiDPI
  included), the viewer renders the visible 512 px tiles of the full-resolution render on a
  worker (`tiles::TileJob`, `flexdrum_imaging::tile::develop_rect`), a batch of 8 at a time
  nearest the center first, and draws them over the scaled view as they land. Each tile goes
  through the view's display conversion (`ViewColor::to_screen`). Tiles are kept per document
  under the render key and dropped when it changes; a slider drag (draft) hides them.
- `tile::develop_rect` renders only the scan pixels a rect depends on (the engine's and the dust
  repair's margins, the bicubic taps of a skew) and equals a crop of `develop` exactly, in every
  orientation, skewed, sharpened and dust-repaired (unit tests). The dust repair and its mask are
  found once on the whole scan (`tile::shared_repair`, the mask kept as its marked pixels) and
  shared by every tile, and by the "before" tiles when their repair is the same. It is made in
  the background once a dust setting renders at fit (#116, `workspace/full_dust.rs`; not under
  the Reduced tile cache), so zooming in finds it made; a repair being made is shared, never
  made twice (`RepairCache::get_or_make`).
- Overlays per tile: each tile keeps the clipping map of its own output-space pixels (made only
  once a clipping overlay is on; a tile rendered before that develops again for it) and makes
  the shadows and highlights overlays from it; its dust mask overlay is the whole-scan mask
  through orientation and skew (`tile::mask_rect`), read a pixel past the tile for the overlay's
  growing. Overlays are made on the worker with the tile, or added to a tile already rendered
  when switched on later (once each; one with nothing to show is not kept). Unit tests check
  every tile's picture and overlays equal the matching crop of the full-size render's.
- Before/after past the view's resolution: the "before" left of the split has tiles of its own,
  rendered with the "before" setting after the picture's tiles in view are done.
- 100 % (Actual Pixels, double-click) is one scan pixel per point; zoom in reaches at least
  400 % of the scan's pixels.
- Navigator: while zoomed in, the whole picture small above the view controls with the part in
  view outlined; click or drag on it to move there.
- Double-click toggles fit and 100 % about the point clicked (on a preview, off the crops; a
  double-click on a crop still zooms onto it). A mouse wheel, Cmd/Ctrl-scroll and a trackpad pinch
  zoom about the pointer; a trackpad's two-finger scroll pans.
- A preview shown past 100 % of its own pixels shows "Preview resolution: scan a crop to see more
  detail" at the viewer's top left.
- Offscreen UI test `tests/ui/zoom-navigator.txt`; harness commands `double-click`, `wheel` and
  `pinch`; state lines `view_percent`, `tiles`, `tile overlays`, `before tiles`, `navigator`,
  `preview hint`.

## Decisions

- Tiles at one level (full resolution) only, scaled by the GPU below 100 %: fewer renders to
  cache, and the zoom range that needs tiles is narrow (view resolution to 400 %).
- Tiles only while zoomed in past fit: at fit the view is close to the screen's size, and tiling
  the whole scan there would render all of it at full resolution.
- A mouse wheel zooms and a trackpad scroll pans (told apart by line versus pixel deltas), as in
  Lightroom and Capture One; Cmd/Ctrl-scroll zooms with either.
- A preview zooms past its resolution (small crops still need room to edit) with a hint, instead
  of capping the zoom.
- The navigator sits above the view controls at the bottom left, clear of the floating histogram
  (top right) and the batch drawer (bottom right).

## Follow-ups

- Space-drag to pan.
- A loupe for focus checks (see [focus-map](focus-map.md)).
- Coarser tile levels (for example half resolution) if large scans pan slowly between 25 and
  50 %.

## How to test

- Unit: zoom/pan transform maths (screen to image and back) including HiDPI scale.
- Offscreen UI: zoom to 100 % on a simulator scan, `shot` and compare a crop of pixels with the
  source image; pan by drag and check the visible rect in `state`.

## Acceptance criteria

- 100 % view of a full scan shows exact source pixels (after rendering) and pans without stalls
  on a 7992 x 7992 image.
