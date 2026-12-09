# Preview cache

Status: done-partly | Size: M | Group: Files and formats
Depends on: nothing

## Goal

Never rescan to edit: keep preview scans and rendered tiles per frame and document, survive app
restarts, and re-render in the background.

## Background

- FlexColor rebuilt its on-screen preview from IFD2 (uncorrected 16-bit preview) of a 3F without
  rescanning (`docs/re/3f-format.md` §5.3), and kept previews per frame in memory only.
- FlexColor previews are fixed at 666 px across (take 4 gives 1998 px, downsampled 3x on the host,
  `docs/re/scan-flow.md` §1.3), which limits crop precision and auto-crop accuracy.
- Done in the app: each `Doc` keeps a downscaled linear `view` and a cached render keyed by
  settings (`rendered_key`), rendering on a background task (`ensure_render`).
- Done (2026-12-09, #353): the cache folder. `flexdrum_library::Cache` keeps entries as files
  `<kind>-<key>` in one folder (`~/Library/Caches/Flexdrum`, the platform cache folder elsewhere,
  `Cache` inside `$FLEXDRUM_CONFIG_DIR` for tests and the harness), with one size cap (Settings >
  Viewer > Cache, 2 GB by default) and one least-recently-used eviction for every kind (a hit
  touches the file's modification time). Its first kinds are a saved scan's working copy (`view`)
  and focus measurements (`focus`), keyed by the scan data hash the library keeps for the file,
  the working size and a format version (`crates/flexdrum/src/scan_cache.rs`); reopening a scan
  reads them instead of the whole 3F (docs/perf/scan-cache.md).
- Not done: live scanner previews in the cache (a kind of their own, keyed as below), previews
  surviving a restart, and per-holder preview reuse when the same holder is reinserted.

## Implementation ideas

- Scope note: this item covers live previews from the scanner. Thumbnails and rendered previews of
  saved scans, and the shared cache directory and eviction, belong to `library-management.md`
  (one `previews` table for both). Done there (2026-12-05): the library's `previews` table holds
  a 256 px JPEG thumbnail per scan (from the 3F's thumbnail tag on import, re-rendered after
  each edit) and the Library view shows them. Live scanner previews (key = scanner serial +
  holder + frame + calibration date), the cache folder and eviction are still open here; add
  them as `previews` rows of their own kind (the table is keyed by scan today, so this needs a
  schema migration with its own key column).

- Keep the full 1998 px take-4 preview (no 3x downsample) as the cached preview; it costs no
  extra scan time (inferred: the scanner delivers 1998 px either way).
- Disk cache: a `preview` kind in the cache folder above (same folder, cap and LRU):
  key = scanner serial + holder code + frame + calibration date; value = 16-bit linear preview
  plus metadata.
- Session restore: reopen the last session's previews and crops on launch, marked "cached" with
  the age, and a one-click "Refresh preview".
- Rendered tiles: a small LRU of rendered preview images keyed by `(doc, settings hash, zoom
  level)` so undo/redo and before/after are instant.
- Thumbnails for the filmstrip from the cache, not re-rendered on scroll.

## Open questions and risks

- Stale previews: film may have been swapped in the same holder. Show the age prominently and
  rescan automatically when a scan is started from a stale preview (or compare a quick strip read).

## How to test

- Unit: cache keying, eviction, corrupted-entry recovery.
- Offscreen UI: preview, quit (drop harness), relaunch with the same cache dir, `expect` the
  cached preview and crops in `state` without a scan command in the simulator log.

## Acceptance criteria

- Reopening the app restores previews and crops with no scanner activity.
- Edits on a cached preview render under 100 ms at fit-to-window size.
