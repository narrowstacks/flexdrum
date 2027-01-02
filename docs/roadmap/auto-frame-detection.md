# Automatic frame detection, cropping and deskew

Status: done-partly (follow-ups listed) | Size: L | Group: Holders and frames
Depends on: crop-editing (to show and adjust results), preview-cache; rotate-and-mirror for the
quarter-turn part

Implemented (2026-12-05):

- Detection (`crates/flexdrum-imaging/src/detect.rs`, pure, on the linear preview shrunk to about
  1400 px on the long side with exact area averaging). A picture score per pixel: slides by mean
  density below the rebate's 97th percentile, negatives by the largest channel distance from the
  film base; open light (no film) scores zero. A 3x3 opening removes specks. The column profile
  gives the film's span across, the row profile the runs of picture along the strip; runs are
  merged and split with the holder's nominal picture size as a prior (cut at the emptiest row,
  or at the expected position when frames touch). Each frame's four edges are located to a
  fraction of a pixel (transmittance centroid across the step) and fitted with a robust line
  (iterative least squares with MAD rejection). Skew is the confidence-weighted consensus of the
  edge angles that agree within 0.35 degrees, shared across a strip. Frames cut short by a dark
  band at an edge are grown to the nominal (or, with three or more frames, the median) length on
  the side with room. Gaps the pitch predicts but that hold nothing become frames flagged
  `blank`. Each frame has a confidence (gap clarity, edge support, size against the prior).
  About 50 to 150 ms per preview.
- Holder prior: `detect::nominal_from_name` maps frame names to real picture sizes (24x36, 60x60
  is 56 x 56 mm, 60x45 is 56 x 41.5 mm, inch sheets less a margin). Mixed holders ("60x60 /
  60x45") get no prior.
- Deskew (`crates/flexdrum-imaging/src/straighten.rs`): Catmull-Rom resampling, multithreaded,
  keeps the largest upright rectangle of the box at that angle. A skewed crop scans its
  axis-aligned bounding box (so the scan request and the raw data are unchanged); development
  (`develop::orient_image`, `orient_bands`, so the viewer, TIFF, JPEG/PNG/WebP/AVIF and DNG
  exports) straightens before the quarter turns. Skews under 0.1 degree are ignored, over 20
  refused.
- Storage: the fine angle is Flexdrum state in the setting key `FlexdrumSkew` (next to
  `FlexdrumEngine` and `FlexdrumGrayMix`), not the planned `Flexdrum.Geometry`. FlexColor's
  ImageDescription has no angle (verified in `re/decomp/CImageDescription.c`: `EncodeTo` writes
  Frame, Mirror, Resolution, Descreen, AdaptiveLight, Zoom, CropLeft/Top/Right/Bottom, Rotation
  (a short, quarter turns), CaptureType, Exposure, Aperture, ResizeLevel, ISO, AutoFocus,
  FeederPosition; the binary description v11 in `settings.rs` has no angle either).
  `develop::flexcolor_setting` drops the key, so the FlexColor flavor keeps the raw scan of the
  bounding box with the quarter turns only.
- App: Edit > Detect Frames (Shift Cmd/Ctrl D) and Add Detected Frames, and a "Detect frames" row
  in the Crops section. Detect replaces the preview's crops, Add keeps them and adds frames that
  have no crop; either is one undo step. Blank frames are left out and named in the status line,
  low-confidence ones too. `Crop` carries `skew`; the viewer draws the turned picture inside a
  skewed crop's box, crop rows show the angle, and output sizes, estimates and crop thumbnails
  are of the straightened picture.
- Settings > Scanning > Frame detection: "Keep film base" (-2 to +5 mm in 0.5 mm steps, default
  0; below zero trims into the picture) and "Straighten skewed frames" (on by default; off, the
  crop is the box holding the turned picture, unstraightened).
- `flexctl detect FILE` (3F or TIFF) or `flexctl detect --sim-strip 35mm,skew=1.5`: prints each
  crop in cm, picture size, skew and confidence; `--margin`, `--nominal WxH`, `--no-nominal`,
  `--positive`, `--dpi`, and `--overlay out.tif` to draw the result.
- Simulator: `SimStrip` (`crates/flextight/src/sim.rs`) renders 35 mm x6, 120 x3 or single
  frames, negative or slide, color or B&W, with skew, blank frames and pitch; the app picks it up
  from `FLEXDRUM_SIM_STRIP`.
- Tests: synthetic strips with soft edges and noise (six 35 mm, three 120, single frame, skewed
  slides and negatives, B&W, dark picture edges, tight and uneven spacing, blank frame, no film),
  within 0.1 mm and 0.005 degree on the synthetic set; straighten round trip; skew kept by the
  Flexdrum flavor and dropped by the FlexColor flavor; one-step undo; crop margin and clipping;
  `tests/ui/detect-frames.txt` (detect, undo, add, margin, straighten off, scan a skewed crop).
  `crates/flexdrum-imaging/tests/detect_real.rs` runs on a real scan named by `FLEXDRUM_REAL_3F`.
- Picture as clear as the base (or as dense as a slide's rebate) at a side (#292, 2026-12-25):
  a side with no edge line, or a line along only part of it, is looked for again farther out, as
  a faint straight step averaged along the whole side. If there is none, the side goes to the
  holder's picture size, or to the camera format (35 mm and 120) that the other sides tell. A
  picture that then ends within 3 % of the scan's border runs off the scan and gets it all.
- A strip says itself how it is divided (`crates/flexdrum-imaging/src/strip.rs`, 2027-01-02): every
  picture length from a half frame up is tried, and for each one dynamic programming places any
  number of pictures of that length where the rows between them look like rebate and their ends
  are straight steps across the film. The length that explains the strip clearly best wins, and
  the holder's name only breaks near ties. Each plain density the strip shows is tried as the
  rebate. Needs two whole pictures; otherwise the rules below decide.
- Real strips (2027-01-02): 12 whole strips from a lab's 848 (35 mm, 6x4.5, 6x6 and 6x7, color
  negative and slide; #582), told they were in a 60x60x3 holder. Every whole picture's length is
  right on 12 of 12, and detection is sure of every picture on 8 (7 and 2 with the rules below
  alone). The others end in a part of a picture or in fogged film. Lengths also hold on 7 of the
  strips with the room between the pictures cut to 1.4 mm, but one very dark slide strip then
  loses part of the width. The search was tuned on these strips. The 20 single frames below are
  unchanged.
- Without a holder size, a strip of three or more pictures names its own format by its picture
  lengths or its spacing. This puts back a band every picture lost, and keeps half frames and
  panoramics whole in a holder named for another size.
- The dense line of the film's edge, past a narrow rebate at the scan's border, is left out.
- Real scans (2026-12-25): the owner's 20 single-frame scans (17 color and B&W negatives
  of 35 mm and 120, 3 slides of 35 mm, cropped close to the picture at about 3200 dpi).
  Every side within about 0.3 mm of the picture's edge, judged by eye: 11 of 20 before, 19 of 20
  after. The rules were tuned on these same scans, so expect less on others. No strip or whole
  holder preview was among them.
- Real scan check (one color negative, 5.7 x 7.0 cm at 3200 dpi, single frame with thin rebate):
  one frame, skew -0.59 degree, confidence 0.78; the right and bottom edges sit on the
  picture/base boundary, the left and top run off the scan (the crop is clipped to the scan).
  One file is not a quality measure; the 90 % acceptance target is unmeasured.

## Follow-ups

- Measure on real previews of whole holders, and on scans the rules were not tuned on; the
  acceptance target is still open.
- Overlapping pictures (a film transport fault) get touching crops: the second starts where the
  first ends.
- Rebate only 2 or 3 work pixels wide beside the film's edge is not told from the picture (one
  real scan, 0.35 to 0.5 mm off).
- A dark band at the same edge of every frame is grown back only on strips of three or more
  evenly spaced pictures, or with a holder size. On a single frame a straight dark band still
  looks like the picture's edge.
- Strips that mix picture sizes, and a single picture of another size than the holder's name
  says, still follow the holder.
- Aspect presets apply to a skewed crop's box, not its picture; dragging a skewed crop keeps the
  angle with no handle to change it. A rotate handle and manual angle belong in crop-editing.
- The densitometer and the live scan backdrop ignore skew.
- The auto-detect preference (off / suggest / apply after every preview) and per-frame confidence
  drawn in the viewer are not done.
- Document `CFilmDetector`/`AutoCrop` in docs/re and compare with FlexColor's results;
  `3fBleed` could seed the film base margin.
- Check a FlexColor-flavor 3F of a skewed crop in FlexColor 4.8 (expected: the unturned box).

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
  `Mirror` a bool (`docs/re/3f-format.md` §7.2; `crates/fff-format/src/settings.rs`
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
- Offscreen UI: script `tests/ui/detect-frames.txt` (was planned as `auto-crop.txt`) previews the simulated strip and `expect`s the
  crop count and angle in `state`.

## Acceptance criteria

- Synthetic: all frames found on 35 mm x6 and 120 x3 strips, with skew within 0.1 degree.
- Real 3F set: at least 90 % of frames need no manual crop adjustment.
- A FlexColor-flavor 3F of a deskewed crop opens in FlexColor 4.8 with the bounding-box crop.
