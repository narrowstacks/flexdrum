# Library management

Status: planned | Size: L | Group: Library and workflow
Depends on: roll-cataloging-and-metadata (data model); supersedes the disk part of preview-cache

## Goal

A local library of rolls, scans, previews, settings history and file locations, so the user can
browse, search and filter everything they have scanned, reopen work instantly, and survive files
being moved or renamed.

## Background

- FlexColor had no library: files were opened from Finder and previews rebuilt from each 3F's
  IFD2 (`docs/re/3f-format.md` §5.3). It wrote a Finder thumbnail per file.
- Flexdrum keeps documents in memory in the workspace only; `preview-cache.md` plans a disk
  cache of preview scans keyed by scanner, holder and frame. The library generalises that cache to
  all documents and adds structure.
- Every 3F already embeds a 300 px thumbnail (tag 0xC51A) and an 8-bit preview (IFD1), so
  thumbnails can be built quickly without decoding the full image.

## Implementation ideas

Storage:

- SQLite via `rusqlite` (bundled feature, so it builds the same on macOS, Windows, Linux) in
  `~/Library/Application Support/Flexdrum/library.sqlite` (platform data dir elsewhere).
- New crate `crates/flexcolor-library` so the CLI can use it too (`flexctl library ...`).
- Tables (sketch):
  - `rolls(id, label, json, created, modified)` from the roll model;
  - `files(id, path, volume_id, inode_or_file_id, size, mtime, content_hash, kind, flavor,
    last_seen, missing)`;
  - `scans(id, file_id, roll_id, frame_no, holder_code, frame, dpi, width, height, film,
    engine, rating, label, captured, scanned, json)`;
  - `settings_history(scan_id, version, setting_plist, created, note)`: every save adds a version,
    so earlier adjustments can be restored;
  - `previews(key, kind, path, bytes, last_used)` for preview scans and rendered thumbnails, files
    on disk in the cache dir, LRU eviction;
  - FTS5 table over captions, notes, keywords, camera, stock for search.
- Schema migrations numbered in code; the DB is a cache plus index: the files remain the source
  of truth for pixels and settings, so a lost DB can be rebuilt by rescanning folders.

Moved files:

- Identify a file by (volume id, file id/inode) plus a content hash of the header and thumbnail
  tag (fast) with the full hash computed in the background. On "missing", search known library
  folders for a matching hash; offer "Locate..." for the rest. macOS bookmarks (security-scoped if
  ever sandboxed) are an option.
- Watch library folders with the `notify` crate for adds/renames while the app runs.

UI:

- A "Library" mode next to the scanning workspace: rolls list, grid of thumbnails, filters (stock,
  camera, date range, rating, film type, engine, holder, missing files), full-text search box.
- Open any scan into the workspace; the filmstrip shows the roll's other frames.
- Import existing folders of FlexColor 3F files: read settings, IPTC, CSourceInfo (date, dpi,
  frame) and group by folder or date into proposed rolls.

Relation to preview-cache:

- `preview-cache.md` keeps its scope for live previews from the scanner (same table `previews`,
  key = scanner serial + holder + frame + calibration date). Rendered thumbnails of saved scans
  are library entries. One cache directory and one eviction policy for both.

## Open questions and risks

- Network drives and external disks: file ids are not stable on all filesystems; fall back to
  path + size + hash.
- Concurrency: the app and `flexctl` may both write; use WAL mode and short transactions.
- Scope creep toward a full DAM: keep editing in the workspace; the library is for finding and
  organizing scans, not for replacing Lightroom.

## How to test

- Unit: migrations from empty and from each previous version; moved-file matching; FTS queries.
- Integration: import a temp folder of synthetic 3F files, move some, rescan, check relinking.
- Offscreen UI: library mode with a temp `FLEXDRUM_CONFIG_DIR`, filter by stock, `expect` counts.
- Performance: library of 20 000 scans opens and filters in under 200 ms (synthetic rows).

## Acceptance criteria

- Every scan made or opened appears in the library with roll, thumbnail and file location.
- Moving a folder of scans on disk and relaunching relinks them without user action.
- Deleting the database and re-importing the folders restores everything except settings history.
