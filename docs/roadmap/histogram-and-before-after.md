# Histogram and before/after

Status: done (follow-ups listed) | Size: S | Group: UI and workflow
Depends on: icc-color-management (histogram in output space)

Implemented (2026-12-05): live histogram with clipping notes, Lightroom-style clipping overlay toggled with J, before/after split. The histogram and clipping overlays count output-space values (the export's) since the color-managed viewer (icc-color-management phase 2); the "before" half is color managed like the "after".

## Goal

A live RGB/luma histogram with clipping indicators, and a before/after comparison (toggle or
split) against the unadjusted or last-saved state.

## Background

- FlexColor: `THistogramWindow`, `TRGBHistogramView`, `CHistogram`, `CHistogramStretch` in
  `re/decomp`; auto levels clip 0.8 % by default (`docs/re/image-pipeline.md` §I.3).
- Implementation: `render::Histogram`, `ToggleHistogram`, `ToggleCompare`, `ensure_before`.

## Follow-ups

- Clipping overlay: highlight pixels at 0 or full scale per channel in the viewer (Alt-drag on
  levels like Photoshop).
- Histogram of the crop only when a crop is selected; of the raw linear data in a "raw" mode to
  judge exposure and the film base.
- Before/after modes: toggle, split slider, side by side; "before" = defaults for the film type
  or the last saved setting (choice in a small menu).

## How to test

- Unit: histogram bins on synthetic images, crop-restricted histogram.
- Offscreen UI: toggle compare and histogram, `expect` their state; `shot` for visual review.

## Acceptance criteria

- Histogram updates within one render of any edit; clipping counts match the exported file.
