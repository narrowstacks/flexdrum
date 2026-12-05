# Aperture probing for two-aperture holders

Status: planned | Size: M | Group: Holders and frames
Depends on: holder-detection-verification (for hardware), auto-frame-detection (shares the film
test)

## Goal

After reading the holder code of a multi-aperture holder (frames 55, 41, 40, 33), find which
openings hold film and preview only those, like FlexColor.

## Background

`docs/re/frames-and-holders.md` §2.3 (confirmed):

- `FrameApertureUsed` 0x3a665e scans each aperture quickly (central 80 % at low resolution) and
  feeds it to `CFilmDetector`.
- Exactly one aperture used and holder 41 or 55: use that aperture's frame (for example 55 with
  only aperture 2 gives 26 "60x45").
- Holder 40 or 33 with only aperture 1 used: use aperture 1's frame.
- Otherwise keep the whole holder frame. Probing runs for previews, not for 3F scans.

The app's session already previews the detected holder frame (`session.rs`, `Command::Preview`
with `detect`) but has no probing.

## Implementation ideas

- `crates/flextight/src/scanner.rs`: `probe_apertures(holder) -> Vec<bool>`: per aperture, a short
  take-4 scan of a band through its center (a few hundred lines is enough; FlexColor's exact window
  is in `FrameApertureUsed`, decode it).
- Film test in `crates/flexdrum-imaging/src/detect.rs`: "is there film" = median transmittance
  clearly below open light and spatial variance above the empty-glass level. Share it with
  auto-frame detection.
- Apply FlexColor's narrowing rules verbatim by default; add a Flexdrum option "preview only loaded
  apertures" that also works for any custom holder with physical apertures (FlexColor limits it to
  four standard holders).
- UI: show empty apertures grayed in the holder diagram and the filmstrip.

## Open questions and risks

- Cost: each probe moves the drum; FlexColor accepted that. Measure time on hardware.
- Very thin or very dense film could read as empty; prefer false "film present" over false "empty".

## How to test

- Unit: film test on synthetic empty/thin/dense patches.
- Simulator: add per-aperture film presence to `Sim848` (holder 0x760a with film in aperture 2
  only); preview must switch to frame 26.
- Offscreen UI script with `FLEXDRUM_SIM_HOLDER` and a new `FLEXDRUM_SIM_APERTURES=01` variable.
- Hardware: each two-aperture holder the owner has, film in one, the other, both.

## Acceptance criteria

- Matches FlexColor's choice in all combinations for frames 55, 41, 40 and 33.
- Probing adds no more than a few seconds per preview (to be set after measuring).
