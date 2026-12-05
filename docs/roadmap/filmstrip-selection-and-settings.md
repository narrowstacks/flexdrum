# Filmstrip: multi-select, copy/paste settings, close

Status: done (follow-ups listed) | Size: S | Group: UI and workflow
Depends on: preview-cache (thumbnails)

Implemented (2026-12-05): multi-select with Cmd/Shift click and select all, copy/paste/apply (sync) adjustments to the selection, close one or several documents.

## Goal

Work on many documents at once: select several in the filmstrip, copy one document's adjustments
and paste or sync them to the selection, and close or save the selection.

## Background

- Implementation: `marked` set, `click_doc` with modifiers, `SelectAllDocs`, `CopySettings`,
  `PasteSettings`, `SyncSettings`, `close_docs`/`close_marked`, menu items "Copy/Paste
  Adjustments".

## Follow-ups

- Selective paste: a sheet with checkboxes per group (tone, color, engine, sharpening, dust,
  crop, orientation), mirroring FlexColor's grouping of `ImageCorrection` keys (`EncodePartTo`
  groups, `docs/re/3f-format.md` §7.2).
- Never paste crops across different frame sizes unless asked; paste in relative coordinates.
- Close with unsaved changes asks once for the whole selection.
- Filmstrip badges: unsaved, saved flavor (FlexColor/Flexdrum), engine, failed job.

## How to test

- Offscreen UI: select three docs with modifiers, paste settings, `expect` identical engine and
  levels in `state`; close with a dirty doc shows the prompt.

## Acceptance criteria

- Shift and Cmd/Ctrl selection behave like Finder/Explorer lists; paste applies to all selected in
  one undo step.
