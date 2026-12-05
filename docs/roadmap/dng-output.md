# DNG output

Status: planned | Size: M | Group: Files and formats
Depends on: icc-color-management (color matrices), highlight-headroom-calibration

## Goal

Export scans as linear DNG so raw editors (Lightroom, Capture One, darktable, RawTherapee) treat
them as raw data with their own tone and color tools; optionally a positive "flat" DNG.

## Background

- `docs/resolution-and-improvements.md` item 4: keep calibrated linear 14-bit data and edit
  non-destructively; DNG is the natural container.
- FlexColor accepted DNGs from Leica/Hasselblad backs only (`docs/re/3f-format.md` §9); it never
  wrote DNG for scans.
- Flexdrum already has the linear 14-bit scan (Flexdrum flavor stores it losslessly) and a
  linear TIFF export (`ScanDocument::export_linear_tiff`).

## Implementation ideas

- `crates/flexdrum-imaging/src/dng.rs` on top of `tiff.rs`: LinearRaw DNG (PhotometricInterpretation
  34892), 3 samples per pixel, 16-bit, DNGVersion 1.4, UniqueCameraModel
  "Hasselblad Flextight 848", BlackLevel 0, WhiteLevel 16383 (or 65535 after scaling),
  ColorMatrix1/ForwardMatrix1 derived from the scanner characterisation (D50 illuminant), an
  AsShotNeutral of 1,1,1 for slides, a 1024 px preview IFD, and the 3F settings as XMP or a private
  tag for round trips.
- Negatives: two options, both explicit in the export dialog:
  - "Raw negative DNG": the linear transmission, editors must invert (some users prefer this with
    NLP-style plugins);
  - "Positive linear DNG": the modern engine's linear positive before its print curve.
- Large scans: tile the image (TileWidth/TileLength 512) and support BigTIFF-style DNG only if the
  DNG spec and target apps accept it; otherwise refuse over 4 GiB.
- Optional lossless JPEG or Deflate compression (DNG 1.4 supports Deflate for float/int).
- Validate with Adobe's `dng_validate` from the DNG SDK in CI on macOS (download, not vendored).

## Open questions and risks

- Color matrices: a wrong ColorMatrix gives a color cast in every raw editor. Derive it from
  the 848 ICC's A2B at a few patches, then check with a scanned IT8 target if the owner has one.
- Editors may apply camera-specific defaults (lens corrections, noise reduction) poorly to a
  scanner model they do not know; test in Lightroom and darktable.

## How to test

- Unit: tag set and structure; round trip pixel values through a minimal reader.
- `dng_validate` passes on exports from the simulator and real scans.
- Manual: open in Lightroom/darktable; neutral gray patch stays neutral.

## Acceptance criteria

- DNG exports pass `dng_validate` and open in Lightroom, Capture One and darktable with correct
  orientation, size, resolution and neutral color on a gray patch.
