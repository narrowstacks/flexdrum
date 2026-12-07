# Filmstrip: multi-select, copy/paste settings, close

Status: done | Size: S | Group: UI and workflow
Depends on: preview-cache (thumbnails)

Implemented (2026-12-05): multi-select with Cmd/Shift click and select all, copy/paste/apply (sync) adjustments to the selection, close one or several documents. Follow-ups implemented (2026-12-06): selective paste, filmstrip badges, one close prompt.

## Goal

Work on many documents at once: select several in the filmstrip, copy one document's adjustments
and paste or sync them to the selection, and close or save the selection.

## Background

- Implementation: `marked` set, `click_doc` with modifiers, `SelectAllDocs`, `CopySettings`,
  `PasteSettings`, `SyncSettings`, `close_docs`/`close_marked`, menu items "Copy/Paste
  Adjustments".

## Done (follow-ups)

- Selective paste: Edit > Paste Adjustments Selectively (Alt+Shift+Cmd/Ctrl+V) and "Paste some..."
  in the Develop tab open a sheet with a checkbox per paste group: tone, color, film and engine,
  sharpening, dust and grain, crops, orientation (`flexdrum_imaging::paste`, `workspace/paste_sheet.rs`).
  Each document gets one undo step. Plain Paste is unchanged.
- Crops paste as the fractions of the frame they already are, only between previews of the same
  frame, unless "Paste crops onto frames of a different size" is checked. Scans have no crops.
- Closing documents with unsaved changes opens one sheet for the whole selection (Keep Open or
  Close Without Saving); the x on a selected cell closes the whole selection.
- Filmstrip badges: the negative engine (chip on the picture), the 3F flavor with saved or
  unsaved (line under the name), a failed-jobs chip on previews, plus the existing state badge.

## Decisions

- Groups follow FlexColor's `EncodePartTo` grouping, merged to what a user reasons about: sliders,
  curves and histogram are Tone; saturation and color correction are Color; film type, gray mode
  and the Flexdrum engine and gray mix keys are Film and engine. Profiles and output keys are in
  no group, so a selective paste never changes color management.
- A key the source lacks is cleared in the target, so a pasted group ends up as the source has it.
- The sheet starts with the look groups (tone through dust) checked; crops and orientation are
  opt-in because they belong to the frame, not the picture. The choice is kept between uses.
- Plain Paste keeps its old behavior (the whole setting, keeping the target's orientation).
- Orientation moves only between documents of the same kind: a preview's display turn, or a scan's
  rotation, mirror and skew.
- The unsaved prompt is a sheet, not "close again": the old status-line flow also missed the x
  button on a selected cell. Library-linked scans still do not count, since the library keeps their
  edits. "Save All" is not offered: saving asks for a path per document.
- The saved flavor is what this session last wrote, else what the file opened with (a Flexdrum
  block means Flexdrum). Only 3F files get one.
- `FLEXDRUM_NO_LIBRARY` switches the library off for offscreen tests of the close prompt.

## Follow-ups

- A `flexctl` command to paste groups between 3F files.
- A "Save All" choice in the unsaved prompt.
- A failed-job chip on crop cells (the job ring already shows the failure there).
- Pasting a scan's description crop (FlexColor's CropLeft and friends) in relative coordinates:
  Flexdrum does not use that crop yet.

## How to test

- Offscreen UI: select three docs with modifiers, paste settings, `expect` identical engine and
  levels in `state`; close with a dirty doc shows the prompt. `tests/ui/selective-paste.txt` covers
  the sheet, one undo step, and the prompt; unit tests cover the groups and crop rules.

## Acceptance criteria

- Shift and Cmd/Ctrl selection behave like Finder/Explorer lists; paste applies to all selected in
  one undo step.
