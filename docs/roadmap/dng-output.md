# DNG output

Status: done-partly | Size: M | Group: Files and formats
Depends on: icc-color-management (color matrices), highlight-headroom-calibration

Library and CLI implemented (2026-12-05): `flexctl --dng FILE [--dng-content scan|positive]`
writes a linear DNG of the scan or of a negative's linear positive. The app's export option and
`dng_validate` are follow-ups (see below).

## What was done

- `crates/flexdrum-imaging/src/dng.rs` (`dng::export`, `ScanDocument::export_dng`):
  - Layout: DNGVersion 1.4.0.0, DNGBackwardVersion 1.1.0.0. IFD0 is an 8-bit sRGB preview of
    at most 1024 px (NewSubFileType 1, PreviewColorSpace sRGB) and carries the camera tags; one
    SubIFD holds the full image as LinearRaw (PhotometricInterpretation 34892), 3 x 16-bit,
    little-endian, uncompressed strips of about 1 MB, written in bands (`develop::orient_bands`),
    so memory stays at the scan plus one band. Pixels are oriented like the TIFF exports
    (Orientation 1), so readers never have to apply rotation or mirror.
  - Make "Hasselblad", Model and UniqueCameraModel from the scan's scanner name with any
    "Hasselblad "/"Imacon " prefix moved out ("Hasselblad Flextight 848"), DateTime from the scan,
    provenance JSON as ImageDescription (no serial), XResolution/YResolution in both IFDs.
  - Color: CalibrationIlluminant1 D50, ForwardMatrix1 = camera to XYZ D50 with R=G=B=1 mapped
    to D50 white, ColorMatrix1 its inverse, ProfileName saying where it came from.
    `InputProfile::linear_matrix` (`icc.rs`) fits the matrix from the scanner profile: a 7^3 grid
    of linear values, gamma-2.0 encoded (the classic engine's device RGB), through the profile's
    relative colorimetric table to XYZ, constrained least squares. The 848 profile fits with a mean
    Delta E of 7.4 (gamma 1.8 gives 8.2, 2.2 gives 8.0, so gamma 2.0 is right); much of the error
    is the profile's own green-yellow neutral axis (see icc-color-management), which a matrix
    cannot follow and which raw data should not carry. Without the profile the approximate
    profile's sRGB primaries are used, with a note.
  - Contents (`DngContent`):
    - `Scan` (default): the calibrated linear scan unchanged. BlackLevel 35 (the calibration
      pedestal), WhiteLevel 16383 (14-bit clip). Slides: AsShotNeutral 1,1,1. Negatives
      ("raw negative"): AsShotNeutral is the film base (the setting's Flat/Print base, else a
      fitted one), so the orange mask renders gray in the editor, the usual first step before
      inverting (Negative Lab Pro style workflows).
    - `LinearPositive` (negatives): `NegativeParams::linear_positive`, the Flat/Print engine's
      per-channel density normalization turned back into scene-linear light before any output
      curve: `2^(stops * (n - 1))` with n the place in the channel's density range and one common
      `stops` = mean density range / film gamma 0.6 (`FILM_GAMMA`, inferred), clamped to 4..14.
      Scene white sits one stop under full scale (BlackLevel 0, WhiteLevel 65535,
      BaselineExposure +1), so nothing clips. sRGB primaries, as the engines' working space.
      B&W negatives mix to gray with the setting's gray mix in linear light. Classic-engine
      negatives get fitted Flat parameters (with a note); positives write the scan (with a note).
  - Size: classic TIFF only. Raw readers do not take BigTIFF DNGs, so exports that would pass
    4 GiB are refused with a message (the 848's largest scan, about 2.6 GB, fits).
- `tiff.rs`: `write_with_sub_ifds` (SubIFDs tag 330, LONG in classic, IFD8 in BigTIFF), the
  writer split into a reusable `Writer`, `TiffFile::sub_ifds` and `read_ifd_pixels`, RATIONAL and
  SRATIONAL array entries.
- `flexctl`: `--dng FILE` and `--dng-content scan|positive` on `scan` and `convert`;
  `--input-profile` picks the profile for the matrices. It prints levels, neutral, baseline
  exposure, the profile name and notes.

### White level and highlight headroom

Today FlexColor's calibration maps open light to 17406 on the 0..16383 scale (`WhiteTarget` in
the scan metadata), so clear film and the film base clip at 16383 and there is no headroom.
WhiteLevel is the clip, 16383, and BaselineExposure is 0: the editor's white is the clip point.
When highlight-headroom-calibration lands and open light sits below the clip (for example 15000),
WhiteLevel stays 16383 (still the clip) and `dng::baseline_exposure` already returns
`log2((16383 - 35) / target)` (+0.12 stop for 15000) from the scan's `WhiteTarget`, so clear film
renders white by default and the headroom above it stays recoverable with the editor's highlight
tools. Nothing else changes; scans without a `WhiteTarget` use FlexColor's 17406.

### Validation (2026-12-05)

- `tests/dng.rs`: structure and tags read back with our reader (IFD0, SubIFD, levels, matrices
  consistent with D50, neutral, resolution), raw pixels equal the oriented scan, raw negative
  neutral equals the film base, linear positive neutral and scene-linear.
- LibRaw 0.22.3 (`dcraw_emu`, installed with Homebrew): reads the levels, matrices,
  AsShotNeutral and size; linear output in camera colors equals `(v - 35)` scaled to full scale
  within 3 levels of 65535 (`-c 0`; LibRaw scales by 65535/WhiteLevel and by default rescales to
  the brightest sample); a gray patch stays gray in sRGB within 2 %.
- macOS's RAW engine (Core Image through `sips`, macOS 27): renders the DNG at full size and
  orientation; a gray patch, the raw negative's film base and a neutral density on the negative
  render gray within 3 %.
- `tiffinfo` (libtiff 4.7.2) lists every tag and the SubIFD.
- The owner's real color negative (7153 x 8873, `FLEXDRUM_REAL_3F`): the DNG holds the scan
  unchanged and LibRaw decodes it. Rendered by Core Image and LibRaw, the raw negative shows as a
  negative with the orange mask neutralized and the linear positive as a natural, unclipped
  positive; the embedded previews match those renders.
- Not run: Adobe's `dng_validate`, Lightroom, Capture One, darktable, RawTherapee (none
  installed). exiftool is not installed either.

## Follow-ups

- App: a "Linear DNG" choice (scan or linear positive) in the export settings and dialog, part of
  the non-TIFF export work (`non-tiff-export.md`); `crates/flexdrum/src/workspace/` was left alone.
- Run Adobe's `dng_validate` (DNG SDK) on exports, locally and in macOS CI, and open them in
  Lightroom, Capture One and darktable; check a scanned gray patch and an IT8 target if the owner
  has one, then refine the matrix (or add a second illuminant or a HueSatMap from the profile's
  table instead of a plain matrix).
- Compression: lossless JPEG (the usual DNG raw compression) or tiles; Deflate is spec'd for
  floating point DNGs, so check `dng_validate` before using it on integer data.
- Round trips: store the 3F settings (as XMP or DNGPrivateData, without the scanner serial) and
  open a Flexdrum DNG as a document.
- Float32 linear positive (needs the float path in `tiff.rs`, see bigtiff-and-large-scans).
- Measure the film gamma used for the linear positive per film stock instead of 0.6.
- DefaultCrop for scans with a film border, once crops are stored per scan.
- Highlight headroom: verify BaselineExposure with real headroom scans once
  highlight-headroom-calibration exists.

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
