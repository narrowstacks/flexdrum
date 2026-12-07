# Per-crop rotation

Status: done | Size: M | Group: UI and workflow
Depends on: crop editing, rotate-and-mirror, live-scan-preview

Implemented (2026-12-05). See "What exists" below; the original plan follows it.

## What exists

- `Orient { turns, mirror }` (`flexdrum_imaging::orient`, re-exported as `batch::Orient`): mirror then quarter turns clockwise, as FlexColor's
  `Mirror`/`Rotation` and `develop::orient_image`. Composition (`after`, `rotated`, `flipped`,
  `inverse`), point and image mapping. `live::Orientation` is the same type.
- `Crop` keeps its rectangle in film coordinates and gains `orient`. `plan_crop` copies it to
  `PlannedJob::orient`; the request is unchanged. Labels, the batch list detail ("..., 90° right")
  and `Estimate::output` give the output's size. The finished scan's setting gets
  `Rotation`/`Mirror` from the crop (`Orient::apply_to`), in both 3F flavors.
- Previews: `Kind::Preview::display` turns the preview on screen only (part of the undo step,
  never in FlexColor's keys). `OpenDoc::render_setting` puts it into the render. The viewer works
  in view space through `view_crops` / `add_view_crop` / `edit_view_crop`, which map back to film
  coordinates. New crops inherit the display turn; a new preview of the same frame inherits the
  previous preview's turn. Scanning without crops scans the whole frame turned as displayed.
- Controls: Rotate Left/Right (Cmd [ / Cmd ]) and Flip Horizontal turn the selected crop (one undo
  step each), else the preview's display or the scan. Flip is a left-right flip on screen whatever
  the turn (it also reverses the turn), for scans too. Each crop shows an accent tab on the edge
  that will be the top of its scan. Aspect presets and portrait/landscape apply to the output: on
  a crop turned a quarter against the screen the ratio is inverted on screen.
- Live display: previews fill in with their display turn (backdrop and smear turned too); a batch
  job fills in over its crop in its output orientation (a quarter turn against the screen fits the
  turned output inside the crop's rectangle, centered and clipped to it), so the scan line sweeps the way the file will read.
- The holder editor's preview backdrop only uses unturned previews.
- Tests: `batch.rs` (same request for every orientation, swapped output, setting keys, composition
  against `Image::rotate`, view round trips), `doc.rs` (display turn is undoable and leaves the
  setting alone, crops drawn on all 8 display orientations map back exactly, crop rotation undo),
  `live.rs` (all 8 orientations tile and sweep the right way), `tests/ui/crop-rotation.txt`.

## Follow-ups

Done (2026-12-05):

- File names: the `{rotation}` field is the crop's turn as "r90", "r180", "r270", "m" (flipped left
  to right first), "r90m", and empty when upright (`flexdrum_imaging::naming::rotation_code`, which
  `flexctl` uses too; shown in the Settings fields hint).
- Rotate All Crops Left/Right (Alt-Cmd-[ / Alt-Cmd-]) turn every crop of the selected preview, and
  of the other marked previews when several are marked, one undo step per preview. The display
  turn is untouched. Paste/sync still never touch crop orientation.
- Flip Horizontal has a shortcut, Shift-Cmd-H (it also shows in the shortcuts sheet; before, it was
  menu only). Cmd-H is Hide and Alt-Cmd-H the histogram, so the Shift form was the free mnemonic.
- Tests: `doc.rs` (rotate all), `naming.rs`, `tests/ui/crop-rotate-all.txt`.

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
