# Per-crop rotation (planned)

Status: planned | Size: M | Group: UI and workflow
Depends on: crop editing, rotate-and-mirror, live-scan-preview

## Goal

Each crop on a preview carries its own quarter-turn rotation (and optionally mirror), so a roll
loaded sideways or a mix of portrait and landscape frames comes out of a batch already upright.
The preview display, the crop overlays and the live scan display all follow the rotation.

## Background

- Scans already rotate and flip, stored as FlexColor's `Rotation`/`Mirror` (`rotate-and-mirror.md`,
  `docs/re/3f-format.md` §7.2). Previews refuse rotation today (`doc.rs`,
  `PreviewOrientationRefused`) so crops stay in the film's coordinates.
- Batch jobs are planned from crops in `crates/flexdrum/src/batch.rs`; the scanner always reads in
  film orientation, so rotation is a property of the output, not of the scan request.

## Design

- `Crop` keeps its rectangle in unrotated film coordinates (the scan request stays correct) and
  gains `turns: u8` (0..3) and `mirror: bool`. `PlannedJob` carries them, and the finished scan's
  setting gets `Rotation`/`Mirror` from the crop, so the 3F opens upright in FlexColor too.
- Preview display rotation: the preview document can be rotated for display only (stored in
  Flexdrum metadata, not FlexColor's keys). New crops inherit the display rotation; crops drawn on
  a rotated preview are mapped back to film coordinates.
- Controls: with a crop selected, rotate left/right (the existing shortcuts) rotate the crop
  instead of refusing; the crop overlay shows an orientation marker (for example an "up" tick on
  the top edge) and the size label shows the output orientation (W x H after rotation).
- Live scan display: the partial image and the unscanned-area effects are drawn in the crop's
  output orientation, so the scan visibly fills in the direction it will end up (the scan line may
  sweep left-to-right or bottom-to-top on screen).
- Batch list and file names show the rotation; paste/sync of adjustments does not change a crop's
  rotation.

## How to test

- Unit (batch.rs): a rotated crop's scan request equals the unrotated one; output dimensions swap
  for odd turns; the scan's setting carries the rotation.
- Unit (doc.rs): crops drawn on a rotated preview map back to the same film rectangle; undo covers
  crop rotation.
- Offscreen UI: rotate a crop, run a small fast sim batch, `expect` the document's orientation and
  size; screenshots of the rotated overlay and a rotated live scan.

## Acceptance criteria

- A batch of mixed-orientation crops produces upright files without any post-scan rotation.
- The live scan and the preview overlays show each crop in its final orientation.
- Strict FlexColor output stores the rotation in FlexColor's own keys.
