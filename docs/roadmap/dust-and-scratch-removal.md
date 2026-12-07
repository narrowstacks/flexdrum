# Dust and scratch removal

Status: done-partly (follow-ups listed) | Size: L | Group: Image processing and color
Depends on: preview-cache (interactive marking), zoom-and-pan (inspect results)

Implemented (2026-12-05): the classic port, an automatic detector, and a minimal UI.

- `crates/flexdrum-imaging/src/repair.rs`, FlexColor's `CFilmRepairDust2` on a 16-bit copy of
  the linear scan (14-bit scaled up; untouched pixels round-trip exactly):
  - Detection as decompiled (`FindDustAndScratch`): radius `round(dpi/450)`, samples shifted by
    `ceil(log2 n)` before summing, `k = 4(1 - level/100)`, the integer test
    `trunc(mu - v)^2 > (Q - mu^2 N) k^2/(N-1)` in all three channels, FlexColor's row and column
    limits. Growth: clean 4-neighbors of a speck pass `CheckGoodPixels` (red channel, statistics
    over clean pixels), then pixels with 3 of 4 marked neighbors join.
  - Repair as decompiled (`Repair`): marked pixels with two clean 4-neighbors take the mean of
    the two brightest; then horizontal and vertical runs are interpolated between clean ends,
    the shorter run first, with the texture of the column above (`GetRGBTexture`); then up to 4
    rounds over what is left.
  - Grain filter: vertical then horizontal median of 3 with the coherence rule (`Median3RGB`).
  - Each window's statistics are recomputed, not slid; FlexColor's running sums drift slightly.
- `crates/flexdrum-imaging/src/dust.rs`, Flexdrum's detector ("Auto"): mean density of the three
  channels; a difference-of-Gaussians stack for specks 10 to 300 microns (sizes from dpi), seeds
  above `4.5 + 5(1 - level/100)` noise units and a level-dependent density floor, grown over the
  excess above a wide background. A speck is kept only if it is smaller than the largest dust,
  denser than every direction around it (picture detail continues somewhere), and about equally
  denser in each channel (dust is opaque, so neutral). Scratches: a ridge filter across rows or
  columns averaged along about 1 mm (each sample clipped at 3 grain units), kept if long and thin.
  Noise is measured once on a central crop, so the mask does not depend on banding.
- `develop`: `Dust { on, level, grain, detector }` stored in `ApplyDust`/`DustLevel` plus
  `FlexdrumGrainFilter` and `FlexdrumDustDetector` (dropped from the FlexColor flavor). The repair
  runs on the linear scan before any engine (classic, Print, Flat), in renders, previews and
  banded exports (bands carry the repair's margin; Auto computes the whole mask once). Previews
  run it at the preview's dpi, as FlexColor did. The live scan view skips it.
- App: a Dust section (Remove dust, FlexColor/Auto, Level, Grain filter, Show dust mask) and a
  viewer overlay (dust green, scratches yellow, as `ShowDamage`).
- Measured on synthetic grain (sd 60 of 65535) with specks of radius 1 to 3 px and a scratch:
  - Classic at 1800 dpi (radius 4): all 1 px specks found, larger ones missed (the window is too
    small), precision 0.95. At 3200 dpi (radius 7): recall 1.00, precision 0.999, speck error
    5151 to 53.
  - Auto at 3200 dpi: recall 0.99, scratch coverage 0.99, precision 0.996, speck error 5151 to
    174, scratch error 1067 to 211.
- On the owner's 3200 dpi negative (ApplyDust off, so no golden): classic level 50 marks 0.06 %
  of a 2048 px crop (40 ms); level 70 marks 2.3 % (mostly grain). Auto marks 0.07 to 0.08 % at
  levels 30 to 70 (1.5 s release for 2048 px, 0.6 s for the 2400 px view).
- Tests: detection and repair unit tests, synthetic quality tests for both detectors, banded
  export equals a whole render, settings round-trip, the overlay, `tests/ui/dust.txt` on a
  2400 dpi fixture, and `tests/dust.rs` on the real scan (gated on `FLEXDRUM_REAL_3F`).

## Follow-ups

- Golden check against a FlexColor export with ApplyDust on (none of the owner's files have it).
- Classic scratch tracer (`TraceScratch`, `SetScratch`, `IsScratch`: scratch states 2 to 5 on
  every third row or column, enabled at radius 4 and up) is not ported; Auto finds scratches.
- Editable masks (brush to add or remove), mask storage in Flexdrum metadata, inpainting for
  larger areas (the run fill smears texture across specks wider than about 8 px).
- Repair only the visible region at 100 % in the background. The view's repair (image and mask)
  is cached per open document (`render::DustCache`), so only a change to the dust settings or
  the view repairs again; Auto takes about 0.6 s when it does.
- Exactness gaps against FlexColor: no sliding-sum drift in `CheckGoodPixels`; the vertical run
  search is capped at `2r + 50` rows (FlexColor's chunk length, inferred); texture of length 1 or
  less reuses the last value instead of FlexColor's stale buffer; the grain filter treats rows
  1 to h-2 where FlexColor stops at h-3; FlexColor quantizes through its gamma-2 LUT, Flexdrum
  scales the linear 14-bit data. Band seams in exports use a margin, not FlexColor's chunk
  overlap, so they can differ from one whole pass by a pixel or two at the margin limit.
- Auto false positives on dense picture detail (hair, sunglasses) at the view size; tune on more
  scans, and consider per-roll dust statistics.

## Goal

Port FlexColor's dust/scratch/grain repair for the classic engine, then provide a better
non-destructive tool: automatic detection with a visible mask the user can edit, applied at export.

## Background

`docs/re/image-pipeline.md` §II.4:

- The repair runs on the raw, uncorrected lines before any curve, in linear light (data from 3F
  files is squared from gamma 2.0 first). Confirmed.
- Detection (`CFilmRepairDust2::FindDustAndScratch`, confirmed): window radius `round(dpi/450)`;
  a pixel is dust if, in all three channels, it is darker than the local mean by more than
  `k = 4 * (1 - DustLevel/100)` local standard deviations. DustLevel 50 = 2 sigma.
- Scratch tracing is enabled at radius >= 4 (about 1575 dpi and up); details not decoded.
- Repair of small areas: weighted mean of the nearest unmarked pixels up/left/right/down within 4
  px; larger areas use a seed fill (not decoded; weights inferred). Superseded by the decode of
  `CFilmRepairDust2::Repair` above: brightest-pair mean, then textured run interpolation.
- Grain filter: separable 3x3 median with a coherence rule.
- The 848 has a trilinear RGB CCD and no infrared channel (`docs/re/scan-flow.md` §0, §3; inferred
  from the 3-channel line format), so there is no hardware dust detection like Digital ICE.
- Rule "darker than local mean" means dust is only found where it shows dark in the scan. On
  negatives dust blocks light, so it is dark in the scan (bright in the positive); on slides it is
  also dark. Fine; but the same test flags real dark detail such as stars or specular grain at
  high DustLevel (inferred limitation).

## Implementation ideas

- Classic port: `crates/flexdrum-imaging/src/repair.rs` with the detection test exactly as
  documented, the small-area repair, and the grain median; operate on linear 14-bit before the
  classic pipeline, as FlexColor does.
- Flexdrum tool (modern engines and optional for classic):
  - Detection on the linear scan in density space with a multi-scale blob detector (difference of
    Gaussians), size limits from dpi (dust specks 10 to 300 microns), plus a thin-line detector
    for scratches (oriented filters along the drum direction, where scratches usually run).
  - Store the mask as a compressed bitmap or vector list in Flexdrum metadata, so it is editable
    and reapplied at export; nothing touches the raw scan.
  - Inpainting: PatchMatch-style or exemplar fill for larger areas; the simple weighted fill for
    specks.
  - UI: "Show dust" overlay (FlexColor had `DustMark` in preview), brush to add/remove marks.
- Background worker; render only the visible region at 100 %.

## Open questions and risks

- False positives on grain at high resolution: test at 3200 and 8000 dpi on the owner's scans.
- Larger-area repair and the scratch tracer were not decoded; decode more of `CFilmRepairDamage`
  if exact classic matching matters (likely low priority: users will prefer the new tool).

## How to test

- Unit: synthetic image with known specks and a scratch; precision and recall of detection;
  repair error on a smooth gradient.
- Golden: a FlexColor-processed file with ApplyDust on (if the owner has one) compared with the
  classic port.
- Offscreen UI: toggle dust overlay, count marks in `state`.

## Acceptance criteria

- On the owner's real scans, automatic detection removes most visible dust at 100 % zoom with no
  visible damage to grain in a blind comparison against FlexColor's repair.
- Masks survive save and reopen in Flexdrum flavor; the FlexColor flavor keeps
  `ApplyDust`/`DustLevel` so FlexColor reapplies its own repair.
