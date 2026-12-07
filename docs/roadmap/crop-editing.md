# Crop editing

Status: done (follow-ups listed) | Size: M | Group: UI and workflow
Depends on: nothing; feeds crop-aware-optical-zoom and auto-frame-detection

Implemented (2026-12-05): select, move and resize crops, aspect presets (Free, 1:1, 5:4, 4:3, 7:6, 3:2, 16:9, 65:24), arrow-key nudge (small and large steps), delete and clear, crop labels, undo/redo.

Also done (2026-12-05): every crop gets a filmstrip cell (a picture of its scan, turned as it comes
out) before it is scanned; clicking one, or double-clicking a crop on the image, zooms the viewer
onto it. The selected crop carries rotate left/right and flip buttons on the image; the Crops
panel turns one or every crop, and the viewer bar turns the image itself. While a batch scans,
the viewer shows only the crop being scanned.

Done (2026-12-06, issue #95): handles on all 8 points, grabbed within 7 screen points (less on
crops under three grabs across, so their middle still moves them), at any zoom including the
full-resolution tiles. Shift on a handle keeps a free crop's aspect, Alt resizes about the
center (Alt elsewhere still pans). With a preset, edge handles also work: the other side follows,
centered. Presets take the selected crop's orientation and `X` (Swap Crop Orientation) turns it;
the new Frame preset is the holder's nominal aspect. The Crops section has numeric entry for the
selected crop: place and size on the film in mm, output size in px (Return or leaving a field
applies it as one undo step), with the optical dpi under it; the crop's label on the image keeps
showing size, dpi and pixels while it is dragged. `Crop::to_mm` / `with_mm` (`batch.rs`) is the
one preview-to-mm conversion: scan requests (and so the scan's recorded crop) and numeric entry
use it. Covered by unit tests (`batch.rs`, `doc.rs`, `viewer.rs`) and `tests/ui/crop-handles.txt`.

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

- Numeric entry in inches or cm, and a unit setting (FlexColor's Units menu); entry for several
  crops at once.
- Snap to detected frame edges (`auto-frame-detection.md`) with a modifier to disable snapping.
- Rotated crops for deskew: a rotate handle that edits the fine angle, stored in Flexdrum metadata.
- Write 3F `CropLeft..CropBottom` from `Crop::to_mm` once a FlexColor file with a nonzero crop
  shows what FlexColor does with them (see Decisions).

## Open questions and risks

- Preview coordinate precision: a 666 px FlexColor-size preview is coarse for 8000 dpi crops; the
  1998 px preview (`preview-cache.md`) helps.

## Decisions

- 3F `CropLeft..CropBottom` stay 0 (whole frame): a real FlexColor 4.8.13 scan (3200 dpi, a crop
  of frame 11) stores all four as 0, and FlexColor's handling of nonzero values on open is
  unknown. The crop goes into the 3F through Flexdrum's provenance (`crop_cm`, from the scan
  request, which `Crop::to_mm` makes).
- Numeric place and size are on the film as the scanner reads it (the same as the crop list's
  "at" and `CropLeft`), output pixels as the scan comes out (after its turn).
- Output pixels are reached by rescaling the crop a few times against the plan, since with the
  lens zooming the dpi depends on the crop's width.
- The handle hit area stays a fixed size on screen (so it scales with zoom in image terms) and
  shrinks on small crops, rather than growing them out of reach of a move.
- Presets follow the selected crop's orientation when picked; drawing a new crop uses the
  current Landscape / Portrait choice (X or the panel switch).
- Frame aspect comes from the frame's name (`24x36`, `60x70`, `4"x5"`, A4); frames without one
  (35 mm Slide, Transmission) have Frame disabled.

## How to test

- Unit: preview to mm conversion for every standard frame, aspect constraint maths, nudge steps.
- Offscreen UI: drag edges and corners, apply presets, nudge with keys, `expect` crop values in
  `state` (pattern of `tests/ui/batch-scan.txt`).

## Acceptance criteria

- Every crop operation is reachable by mouse and keyboard and covered by an offscreen script.
- A crop drawn on a preview, scanned and saved has the same mm extents in the 3F as shown in the UI
  (within one preview pixel).
