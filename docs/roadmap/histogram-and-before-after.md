# Histogram and before/after

Status: done (crop histogram, raw histogram and the before choice landed; modes beyond the split remain) | Size: S | Group: UI and workflow
Depends on: icc-color-management (histogram in output space)

Implemented (2026-12-05): live histogram with clipping notes, Lightroom-style clipping overlay toggled with J, before/after split. The histogram and clipping overlays count output-space values (the export's) since the color-managed viewer (icc-color-management phase 2); the "before" half is color managed like the "after".

## Goal

A live RGB/luma histogram with clipping indicators, and a before/after comparison (toggle or
split) against the unadjusted or last-saved state.

## Background

- FlexColor: `THistogramWindow`, `TRGBHistogramView`, `CHistogram`, `CHistogramStretch` in
  `re/decomp`; auto levels clip 0.8 % by default (`docs/re/image-pipeline.md` §I.3).
- Implementation: `render::Histogram`, `ToggleHistogram`, `ToggleCompare`, `ensure_before`.

## Done (#97)

- Histogram of the selected crop only, whenever a crop is selected (the caption says "Crop n" or
  "Frame").
- Output / Raw chips on the histogram: Raw counts the linear scan data before development, with
  a note when values saturate.
- "Before" choice on the split: Saved (the setting as opened or last saved) or Defaults (the film
  type's defaults, orientation kept).

## Decisions

- The crop is its bounding box (skew is ignored): the histogram is a quick exposure read, and
  the box is what the scan covers.
- The crop histogram is counted from the rendered output picture kept with each render, on
  demand and cached by render and crop, so moving a crop never re-renders.
- Raw uses the working copy's linear data with 3 channels even for gray films, so the three
  channels' film base shows; it is not affected by the clipping toggles (those mark output).
- The Output/Raw choice and the "before" choice are session state, not saved preferences: they
  are inspection aids, and reopening on the output histogram and the saved setting is the least
  surprising.
- "Saved" follows saves: a Flexdrum save makes the current setting the new "before"; opening a
  file starts it as the opened setting.
- The "before" menu is two chips on the split's Before label, a small menu in the viewer.

## Follow-ups

- Clipping overlay: highlight pixels at 0 or full scale per channel in the viewer (Alt-drag on
  levels like Photoshop).
- Before/after modes: toggle and split slider exist; side by side does not.
- Log-scaled bins for the raw histogram.

## How to test

- Unit: histogram bins on synthetic images, crop-restricted histogram.
- Offscreen UI: toggle compare and histogram, `expect` their state; `shot` for visual review
  (`tests/ui/histogram.txt`, `tests/ui/histogram-crop-raw.txt`).

## Acceptance criteria

- Histogram updates within one render of any edit; clipping counts match the exported file.
