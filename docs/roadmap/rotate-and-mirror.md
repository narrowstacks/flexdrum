# Rotate and mirror controls

Status: done (follow-ups listed) | Size: S | Group: UI and workflow
Depends on: nothing; auto-frame-detection adds fine rotation

Implemented (2026-12-05): rotate left/right and flip for scans, stored as FlexColor's `Rotation`/`Mirror`.

## Goal

Quarter-turn rotation and horizontal flip per document, stored the way FlexColor stores them, plus
fine rotation stored in Flexdrum metadata.

## Background

- 3F `ImageDescription`: `Rotation` 0..3 quarter turns (a value of 1 read from old files is mapped
  to 0 by `DecodeFrom` 0x2f77cc, an odd rule worth testing against real old files) and `Mirror`
  bool (`docs/re/3f-format.md` §7.2; `settings.rs`). FlexColor applies mirror in the line pipeline
  after color stages (`docs/re/image-pipeline.md` §II.1 step 7).
- Implementation: `RotateLeft`, `RotateRight`, `FlipHorizontal` actions and `orient(turns, mirror)`.

## Follow-ups

- Done in `per-crop-rotation.md`: crops stay in film coordinates and carry their own turn;
  previews turn for display only. Flip Horizontal now flips left to right on screen whatever the
  turn (it reverses the turn too); before, on a quarter-turned scan it flipped top to bottom.
- Fine rotation (deskew) via the crop's rotate handle, Flexdrum metadata only
  (`auto-frame-detection.md`).
- Check the order of mirror and rotation against FlexColor (mirror then rotate, or the reverse) on
  a real file with both set.

## How to test

- Unit: composition of turns and mirror; crop coordinates through all 8 orientations.
- Offscreen UI: rotate and flip, `expect` Rotation/Mirror in `state`; save strict 3F and read back.

## Acceptance criteria

- All 8 orientations round-trip through both 3F flavors and display identically after reopening.
