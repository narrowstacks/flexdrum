# Dust and scratch removal

Status: planned | Size: L | Group: Image processing and color
Depends on: preview-cache (interactive marking), zoom-and-pan (inspect results)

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
  px; larger areas use a seed fill (not decoded; weights inferred).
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
