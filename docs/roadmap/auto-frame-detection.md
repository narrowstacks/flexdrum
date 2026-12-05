# Automatic frame detection, cropping and deskew

Status: planned | Size: L | Group: Holders and frames
Depends on: crop-editing (to show and adjust results), preview-cache; rotate-and-mirror for the
quarter-turn part

## Goal

On every preview, find the picture area(s) on the film and propose crops: one frame for single
holders and large formats, as many frames as can reasonably be found on strips (35 mm x6, 120 x3,
mixed spacing). Measure skew and straighten it where present. A "keep film base" margin setting
controls how much rebate stays around each crop.

## Background

- FlexColor already had an auto crop, not yet documented in docs/re (from the decompile under
  `re/decomp`, structure confirmed, algorithm not decoded):
  - `CImageData::AutoCrop` 0x2f0c78 runs a `CFilmDetector` over the 16-bit preview.
  - Callers: `CCaptureFlow::AutoCrop(CFileSpec)` 0x28e15c (on a saved 3F's IFD2 preview),
    `CCaptureFlow::Scan` 0x2921b6, and `CCaptureFlow::Scan3F` 0x293a64, which builds a
    `vector<sAutoCropInfo>` and calls `PrepareScan3F` per entry. So Scan 3F could scan several
    auto-detected pictures from one preview.
  - Margin: preference key `3fBleed` (`CPreferences` +0x148, short), converted with
    `bleed * dpi / 254 + 0.5`, so it is in tenths of a millimeter (unit inferred from the formula).
    A `CropOption` preference sits next to it (meaning unknown).
  - `CFilmDetector` methods include `HorizontalEdge`, `VerticalEdge`, `CropEdge`,
    `SearchNextPicture`, `DistanceToPicture`, `ExtractPictureDivisions`, `CalcFilmType`.
    `CalcAngle` is the angle between two RGB vectors (a color similarity test), not geometric
    skew. No deskew was found (inferred from the method list).
  - `CScannerSCSI::AdjustCropToCalibratedWidth(sAutoCropInfo)` trims crops to the illuminated
    width found during white calibration (`docs/re/scanner-lifecycle.md` §4.3).
- 3F settings hold only quarter-turn rotation and mirror: ImageDescription `Rotation` is 0..3 and
  `Mirror` a bool (`docs/re/3f-format.md` §7.2; `crates/flexdrum-imaging/src/settings.rs`
  `ImageDescription`). Crops are axis-aligned, in millimeters.
- Flexdrum already writes its own metadata under the `Flexdrum` key of the 0xC519 plist
  (`ScanMetadata` in `settings.rs`), which FlexColor ignores and the strict flavor omits.
- Holder geometry gives strong priors: frame pitch and count per holder
  (`crates/flextight/src/frames.rs`, `docs/re/frames-and-holders.md` §1.3).

## Implementation ideas

Detection (`crates/flexdrum-imaging/src/detect.rs`, pure, works on the linear preview):

1. Normalize: divide by the film-base estimate (negatives) or use transmittance (slides), work in
   log density, downsample to about 1000 px on the long side.
2. Profiles: column and row means of a "picture-ness" score (density away from base and away
   from the holder mask, plus local variance). Frame gaps on negatives are near base density; on
   slides they are near opaque.
3. Edges: per side, robust line fit (RANSAC over gradient maxima along the expected edge) gives
   position and angle. Skew = median angle of the four edges, if they agree within 0.3 degrees.
4. Strips: use the holder's frame pitch as a prior, then search the profile for gaps near the
   expected positions (FlexColor's `SearchNextPicture` idea); accept non-standard spacing (half
   frames, panoramic) when gaps are clear. Return as many frames as have confidence above a
   threshold, each with a confidence value.
5. Margin: expand each crop by the "keep film base" setting (mm, default 0, range -2 to 5; a
   negative value trims inside the picture edge).

Storage:

- Flexdrum flavor: `Flexdrum.Geometry = { angle_deg, crop_rotated: {cx, cy, w, h} }`; quarter
  turns and mirror stay in the standard keys.
- FlexColor flavor: IFD0 keeps the raw scan; `CropLeft..CropBottom` get the axis-aligned bounding
  box of the rotated crop, `Rotation` the quarter turns; the fine angle is dropped. FlexColor
  shows a slightly larger, unrotated crop.
- TIFF/DNG export applies the fine rotation (high-quality resampler, for example Lanczos3) and
  crops to the rotated rectangle.
- Scanning: the optical scan covers the bounding box (plus margin) so nothing is lost.

UI: an "Auto" crop button and preference (off/suggest/apply), detected crops drawn with their
confidence, rotate handle shows the measured angle, one click to accept all.

## Open questions and risks

- Dense slide frames with dark edges and thin negatives with low contrast near the rebate are the
  hard cases; expect to tune on the owner's real 3F files.
- Mixed content in one holder (a strip of 3 with one blank frame): blank frames should be found
  but flagged, not silently dropped.
- Should the FlexColor flavor store the rotated pixels instead? No: it must keep the raw scan.
- Document `CFilmDetector`/`AutoCrop` in docs/re first so Flexdrum can at least match
  FlexColor's results on easy cases.

## How to test

- Unit: synthetic strips (rendered frames with known positions, gaps, skew, noise) through
  `detect.rs`; tolerance 0.5 % of frame size and 0.1 degree.
- Real files: the owner's untouched 3F scans (project note "Real 3F test files") as fixtures kept
  outside the repo; a `flexctl detect FILE` command prints the crops for manual review.
- Simulator: add a film function with multiple frames, gaps and a configurable skew to `sim.rs`;
  preview, detect, scan the crops.
- Offscreen UI: script `tests/ui/auto-crop.txt` previews the simulated strip and `expect`s the
  crop count and angle in `state`.

## Acceptance criteria

- Synthetic: all frames found on 35 mm x6 and 120 x3 strips, with skew within 0.1 degree.
- Real 3F set: at least 90 % of frames need no manual crop adjustment.
- A FlexColor-flavor 3F of a deskewed crop opens in FlexColor 4.8 with the bounding-box crop.
