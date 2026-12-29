# Library management

Status: done-partly (follow-ups listed) | Size: L | Group: Library and workflow
Depends on: roll-cataloging-and-metadata (data model); supersedes the disk part of preview-cache

Implemented (2026-12-05), first phase:

- Crate `crates/flexdrum-library` (SQLite through `rusqlite` 0.40 with the `bundled` feature:
  SQLite's C source compiled per target, FTS5 on, no system library; checked with
  `cargo check --target x86_64-apple-darwin`). Shared by the app and `flexctl`. The database is
  `library.sqlite` in the config folder (`$FLEXDRUM_CONFIG_DIR`, else
  `~/Library/Application Support/Flexdrum`), WAL mode, one connection behind a mutex held only
  for short statements (hashing and tag reading run outside it).
- Schema (version 1, `schema.rs`): `meta` (library values: imported folders, roll migration
  time), `rolls` (the `catalog::Roll` as JSON plus label, stock, camera, lens, shot date and the
  next frame number), `files` (path, size, mtime, SHA-256 content hash, kind, missing,
  last seen), `scans` (file, roll, frame number and sort key, stock, camera, caption, film,
  engine, size, dpi, rating, shot and scan dates, the current setting, the current history step,
  `copy_of` and `copy_name` for virtual copies), `scans_fts` (FTS5 over name, roll, stock,
  camera, lens, caption, notes, keywords and path), `previews` (JPEG thumbnails, 256 px),
  `history` (every committed setting of a scan, binary plist, with a label) and `snapshots`
  (named settings). Indexes on every filter column. Versions are SQLite's `user_version`;
  migration N runs in one transaction; a newer database is refused and left alone, an older one
  is copied to `library.vN.bak` (`VACUUM INTO`) before it is migrated.
- Rolls: the app's Roll section now keeps rolls in the library (`flexdrum_library::Rolls`). On
  every start the JSON files of `Rolls/` are copied in: all of them the first time, later only
  files written since (by a session that ran without the library). The files are never changed
  or deleted. When the library cannot be opened, the Roll section reads and writes the JSON files
  as before.
- Import (`Library::import_paths`, `register_file`): 3F (`.fff`, `.3f`) and TIFF files and
  folders of them, all depths. A 3F is read from its tags only (settings, roll and frame,
  dpi, size, created date; the thumbnail from tag 0xC51A, turned as the setting asks); a 16-bit
  RGB TIFF of scan data is decoded and developed with the default color negative setting, as the
  app opens it; other files are skipped with a reason. A known file with the same size and
  mtime is skipped without hashing. A scan's roll comes in from its own copy when the library
  does not have it, and the roll's next frame number counts on past imported frames. Every scan
  made (batch) or opened (File > Open) joins the library in the background.
- Moved files: `verify` marks files that are gone; `relink(roots)` hashes only files with the
  size of a missing one and moves a matching row to the new path, keeping the scan's id, history
  and snapshots; importing a folder that holds a missing file's content relinks it too.
  `relink_nearby` searches the imported folders, their parents and the nearest existing folder
  above each missing file (a renamed or moved roll folder), and runs at every app start in the
  background. "Find moved files..." in the Library adds a folder to search.
- In step with the disk (#592, `sync.rs`, `watch.rs`): `FolderWatch` follows the imported folders
  with `notify` and reads each one as a whole at start (and when its drive comes back).
  `sync_paths` marks files that are gone, relinks renamed and moved ones by content (or by scan
  data, when another program also saved new settings), and adds new 3F files. It leaves out new
  TIFFs, exports, copies of known scans, backup folders, files that are not whole yet and scans
  the user removed (`left_out` in `meta`). A known file whose content changed is for the archive
  check. An imported folder that was itself renamed or moved is followed at its new place.
- Locate... for one missing file (`locate_file`: same content or same scan data only), which also
  finds the missing files that made the same move, and Remove from library... for the selected
  scans (`remove_scans`).
- Non-destructive editing (`history.rs`): a scan's first step is its file's setting ("As
  scanned"). An open scan that is in the library writes each finished edit (one undo step of
  the window; a slider drag is written when released) as the next step, labeled by what
  changed ("Exposure +0.30 EV", "Film: B&W negative", "Rotate"); undo and redo move the current
  step; an edit after an undo drops the undone steps, as the window's undo stack does. Reopening
  the scan, also after a relaunch, brings back its current setting and its steps as undo and
  redo history (`OpenDoc::seed_history`). The file is only written by an explicit save; closing
  a linked scan with edits asks nothing (the library has them). Up to 1000 steps per scan; the
  first is always kept.
- History section in the adjustments panel (linked scans): the last 30 steps, newest first,
  current one marked; clicking a step restores it as a new step ("Restore: ..."); snapshots by
  name (a name field and "Snapshot"), restoring one is a new step too; "Virtual copy".
- Virtual copies: a `scans` row with `copy_of` set, the same file, its own setting, history,
  rating and thumbnail (it shows its scan's until edited). Listed right after their scan with a
  COPY badge.
- Library view (toolbar "Library", `workspace/library.rs`): rolls with counts, search (word
  prefixes over FTS5), film, film stock and rating filters, missing files only; a grid of
  thumbnails (any number of scans: only the cells and thumbnails in view are made, #592) with title (roll and frame number), stock,
  film and stars; the selected scan's details (roll, frame, stock, camera, caption, film,
  engine, size, dates, edit steps, path), star rating, Open (double-click too), Virtual copy and
  its snapshots. Thumbnails load in the background; edits regenerate the scan's thumbnail.
- Order and selection (#592, `library/load.rs`, `library/selection.rs`): a sort menu (roll, scan
  date, file name, rating) that the filmstrip and the contact sheet follow; the arrow keys, Home,
  End, Shift for a range, Select All, and Enter to open.
- flexctl: `flexctl library import PATHS...`, `list` (`--search`, `--roll`, `--stock`,
  `--film`, `--rating`, `--from`, `--to`, `--missing`, `--rolls`), `relink [FOLDERS...]` and
  `history ID`; `--library FILE` picks another database.
- Performance (`benchmark_20000_scans`, ignored; `cargo test -p flexdrum-library --release --
  --ignored --nocapture`, Apple silicon): 20 000 scans on 200 rolls filled in 0.56 s; open
  0.4 ms; all 20 000 rows 35 ms; first 500 8 ms; text search 1 ms; one roll 0.4 ms; stock
  (first 500) 9 ms; rating and date 4.5 ms; count 3 ms.
- Tests: schema (empty, each older version, newer refused), roll round trip and JSON migration
  (files kept, library edits not overwritten, later fallback files picked up), import of a
  synthetic folder (rolls, frames, captions, ratings, thumbnails, skipped non-scans, unchanged
  on re-import), search and every filter, moved and renamed files relinked nearby and by
  re-import with ids kept, history across reopening (undo, edit after undo, snapshots, restore
  as a step), virtual copies independent, removal; `OpenDoc::seed_history` undo and redo; UI
  `tests/ui/library.txt` (import, browse, search, filters, rating, open, edits as steps, undo,
  snapshot, relaunch with the `restart` harness command, undo and redo across it, snapshot
  restore, virtual copy). The harness gained `library-fixture`, `library-import` and `restart`.

### Follow-ups

- History in the file: the roadmap's Flexdrum-only metadata key inside the 3F (stripped by
  strict FlexColor saves), so deleting the database and re-importing restores history and
  snapshots. Today they live in the library only (the acceptance criterion about rebuilding
  from files is not met for history).
- Preview the step under the mouse; Alt-click to compare a step with the current state in the
  before/after split; "FlexColor default" as a reset target next to "As scanned".
- Roll-level batches: paste or sync to many frames as one step per frame with a shared batch
  id, undone together.
- Exports record the step or snapshot they were rendered from (scan-provenance-metadata).
- Identify files by volume and file id too, and a fast partial hash with the full hash in the
  background (today a new, moved or changed file is hashed in full).
- Live scanner previews (preview-cache) and larger rendered previews on disk, as kinds of the
  cache folder (`flexdrum_library::Cache`, done 2026-12-09 with scans' working copies and focus
  maps: one folder, one size cap, one LRU; thumbnails stay in the `previews` table).
- Grid: date-range and engine, camera and holder filters in the app (flexctl has dates), grouping
  into proposed rolls by folder or date for unassigned imports, editing roll and frame fields
  from the Library.
- The library's roll and frame are updated from an open scan's Roll section; edits made by
  `flexctl roll set` reach the library on the next import of the file.
- Compaction (keep every step for 30 days, then only snapshots).

## Goal

A local library of rolls, scans, previews, settings history and file locations, so the user can
browse, search and filter everything they have scanned, reopen work instantly, and survive files
being moved or renamed. Editing is non-destructive: the scan's pixels are never changed, every
adjustment is a recorded step, and any earlier state can be restored, compared or branched.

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

Non-destructive workflow and edit history:

- The raw scan is the negative: linear 16-bit pixels in the 3F are written once and never
  rewritten by an edit. Everything the user does is a setting change, and every output (TIFF,
  JPEG, DNG, prints) is a render of a scan at a named state.
- Persistent edit history: the in-session edit history (`crates/flexdrum/src/doc.rs`, one gesture
  = one step) is saved with the scan, so undo survives closing the document and relaunching. Each
  step stores a short label ("Exposure +0.3 EV", "Crop 3:2", "Paste from frame 12"), a time and the
  setting diff (or the full setting every N steps for fast seeking).
- Where it lives: in a Flexdrum-only metadata key inside the 3F (strict FlexColor output strips it,
  like the gray mix key), mirrored into `settings_history`. The file stays the source of truth, so
  deleting the database no longer loses history (acceptance below changes accordingly). Cap and
  compact old steps (for example keep every step for 30 days, then only snapshots).
- History panel: a list of steps for the selected scan; click a step to preview it, "Restore" to
  make it current (restoring is itself a step, nothing is discarded). Keyboard: Cmd-Z/Shift-Cmd-Z
  as today, plus Alt-click a step to compare it with the current state in the before/after split.
- Snapshots: user-named states ("Print version", "Contact sheet") pinned in the history; exports
  record the snapshot or step they rendered (ties into scan-provenance-metadata), so an old export
  can be reproduced exactly.
- Virtual copies: several independent edit branches of one scan (for example a B&W and a color
  version of the same color negative) without duplicating pixels; each is a library row pointing
  at the same file with its own history. Shown as stacked items in the grid and filmstrip.
- "As scanned" and "FlexColor default" are always available as reset targets.
- Roll-level edits: paste or sync adjustments to selected frames records one step per frame with a
  shared batch id, so "undo sync" reverts the whole batch.
- History survives engine changes: steps store engine-independent adjustments
  (`develop::Adjustments`) plus the engine, so restoring an old step also restores the engine it
  used.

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
- Unit: history round trip through a 3F (save, reopen, undo past the reopen); compaction keeps
  snapshots; restore is itself a step; virtual copies have independent histories; strict
  FlexColor save strips the history key and leaves pixels byte-identical.
- Integration: import a temp folder of synthetic 3F files, move some, rescan, check relinking.
- Offscreen UI: library mode with a temp `FLEXDRUM_CONFIG_DIR`, filter by stock, `expect` counts.
- Performance: library of 20 000 scans opens and filters in under 200 ms (synthetic rows).

## Acceptance criteria

- Every scan made or opened appears in the library with roll, thumbnail and file location.
- Moving a folder of scans on disk and relaunching relinks them without user action.
- Deleting the database and re-importing the folders restores everything, including edit history
  and snapshots (they live in the files).
- No edit ever rewrites a scan's pixel data; any earlier step or snapshot can be restored or
  compared, and undo works across relaunches.
- Each export can be traced to the step or snapshot it was rendered from.
