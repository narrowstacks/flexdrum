# Crop editing

Status: done (follow-ups listed) | Size: M | Group: UI and workflow
Depends on: nothing; feeds crop-aware-optical-zoom and auto-frame-detection

Implemented (2026-12-05): select, move and resize crops, aspect presets (Free, 1:1, 5:4, 4:3, 7:6, 3:2, 16:9, 65:24), arrow-key nudge (small and large steps), delete and clear, crop labels, undo/redo.

Also done (2026-12-05): every crop gets a filmstrip cell (a picture of its scan, turned as it comes
out) before it is scanned; clicking one, or double-clicking a crop on the image, zooms the viewer
onto it. The selected crop carries rotate left/right and flip buttons on the image; the Crops
panel turns one or every crop, and the viewer bar turns the image itself. While a batch scans,
the viewer shows only the crop being scanned.

## Goal

Precise, fast crop editing on previews: draw, move, resize from any edge or corner, aspect
presets, keyboard nudging, multiple crops per frame, and live true-dpi feedback.

## Background

- FlexColor: `TCropTracker`, `TCropSizeTracker`, `TCropToolHandler`, `TCropView` in `re/decomp`
  (not documented in docs/re). 3F crops are axis-aligned, in millimeters
  (`docs/re/3f-format.md` §7.2).
- Implementation: crops in 0..1 preview coordinates
  (`workspace/mod.rs` `Crop`), aspect presets Free, 1:1, 5:4, 4:3, 7:6, 3:2, 16:9, 65:24, actions
  `DeleteCrop`, `ClearCrops`, `Nudge*` and `Nudge*Big`, `ToggleCropLabels`.

## Follow-ups

- Handles on all 8 points with a hit area that scales with zoom; Shift locks aspect, Alt resizes
  from the center (common editor conventions).
- Aspect presets orientation-aware (toggle portrait/landscape with `X`), plus "Frame" (the
  holder's nominal aspect).
- Numeric entry in mm and output pixels; show true optical dpi and pixel size while dragging
  (`crop-aware-optical-zoom.md`).
- Snap to detected frame edges (`auto-frame-detection.md`) with a modifier to disable snapping.
- Rotated crops for deskew: a rotate handle that edits the fine angle, stored in Flexdrum metadata.
- Convert 0..1 preview coordinates to mm through the frame geometry in one tested function, used
  for both scanning and 3F `CropLeft..CropBottom`.

## Open questions and risks

- Preview coordinate precision: a 666 px FlexColor-size preview is coarse for 8000 dpi crops; the
  1998 px preview (`preview-cache.md`) helps.

## How to test

- Unit: preview to mm conversion for every standard frame, aspect constraint maths, nudge steps.
- Offscreen UI: drag edges and corners, apply presets, nudge with keys, `expect` crop values in
  `state` (pattern of `tests/ui/batch-scan.txt`).

## Acceptance criteria

- Every crop operation is reachable by mouse and keyboard and covered by an offscreen script.
- A crop drawn on a preview, scanned and saved has the same mm extents in the 3F as shown in the UI
  (within one preview pixel).
