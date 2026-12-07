# Round-trip editing from exports (Proposed)

Status: Proposed | Size: M | Group: Files and formats
Depends on: library-management, non-tiff-export

## Goal

An exported TIFF or JPEG remembers where it came from and how it was rendered, so a user in
Lightroom or Capture One can open it in Flexdrum ("Edit in Flexdrum"), change the inversion from the
original raw 3F, and re-export over the same file with their catalog edits kept.

## Background

- Exports already carry XMP with Flexdrum's own namespace (`FLEXDRUM_NS` in
  `crates/flexdrum-imaging/src/metadata.rs`), EXIF and IPTC, and TIFF exports put the provenance
  block in ImageDescription (`scan-provenance-metadata.md`). Nothing links an export back to its
  source scan or its develop settings.
- The library hashes files (SHA-256 of the whole file, `content_hash` in
  `crates/flexdrum-library/src/import.rs`) and relinks moved files, and keeps the edit history and
  snapshots per scan (`history`, `snapshots` tables).
- Lightroom's "Edit In" passes a file path to an external editor and expects the same file
  rewritten; it re-reads the file afterwards.

## Implementation ideas

- At export, write into the Flexdrum XMP namespace: the source scan's library id and content hash,
  the source path, the export preset, and the develop setting (the same blob as a history entry,
  base64 or as XMP structs). Formats without XMP (none today) get a `name.flexdrum.xmp` sidecar.
- Open handler: when Flexdrum is asked to open an export, read the XMP, find the source scan in the
  library (by id, then hash, then path), open it with the stored setting, and remember the export
  as the target.
- "Update export" action: re-render with the current setting and rewrite the target file in place,
  same format, size, profile and metadata, preserving metadata other apps added (keywords, ratings).
- Register as an editor for TIFF/JPEG on macOS (document types, not default handler) and document
  the Lightroom "Edit In" and Capture One "Open With" setup.

## Open questions and risks

- Rewriting a file another app manages: write to a temp file and rename, keep the original if
  anything fails, and never change the pixel dimensions.
- Metadata other apps added must survive; read the existing XMP and merge, keeping foreign
  namespaces untouched.
- The source 3F may be offline (archive drive); say which file is missing and offer relink.

## How to test

- Unit: export, change the setting, update; the file keeps foreign XMP fields and gets new pixels.
- Offscreen UI: open an export, the source scan and setting load.
- Manual: Lightroom Classic "Edit In" round trip with keywords and rating preserved.

## Acceptance criteria

- From Lightroom, "Edit In Flexdrum" on an export opens the source scan with its setting, and
  "Update export" brings the new render back into Lightroom with its catalog metadata intact.
