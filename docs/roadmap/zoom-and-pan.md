# Zoom and pan

Status: done (follow-ups listed) | Size: M | Group: UI and workflow
Depends on: preview-cache (tiles), unsharp-mask and dust-and-scratch-removal need 100 % views

Implemented (2026-12-05): zoom in/out/fit/100 %, Cmd-scroll zoom, pan with Alt-drag or middle-drag, before/after split view (with histogram-and-before-after).

## Goal

Inspect previews and full-resolution scans at any zoom, with smooth pan, 100 % view for judging
sharpness, grain and dust, and a loupe for focus checks.

## Background

- Implementation: actions `ZoomIn`, `ZoomOut`, `ZoomFit`, `ZoomActual`; pan state in
  `workspace/mod.rs`; drawing in the `viewer` module.
- The app renders a downscaled `view` (`render::VIEW_SIDE`); 100 % of a 7992 px scan needs
  rendering from the full image.

## Follow-ups

- Tiled rendering: when zoom exceeds the view's resolution, render visible tiles (512 px) from the
  full-resolution image on a worker, cache them by settings hash, show the scaled view meanwhile.
- Trackpad pinch and scroll-wheel zoom around the cursor; space-drag to pan; double-click toggles
  fit/100 %.
- Navigator thumbnail with the visible rectangle when zoomed.
- On previews, zoom beyond preview resolution shows a "preview resolution" hint, not fake detail.

## How to test

- Unit: zoom/pan transform maths (screen to image and back) including HiDPI scale.
- Offscreen UI: zoom to 100 % on a simulator scan, `shot` and compare a crop of pixels with the
  source image; pan by drag and check the visible rect in `state`.

## Acceptance criteria

- 100 % view of a full scan shows exact source pixels (after rendering) and pans without stalls
  on a 7992 x 7992 image.
