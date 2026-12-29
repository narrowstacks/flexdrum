# Archive fixity checks (done-partly)

Status: done-partly (AC power and the interval setting deferred) | Size: S | Group: Library and workflow
Depends on: library-management

## Goal

Notice silent damage to the scan archive: periodically re-hash library files, report any file
whose content changed without Flexdrum writing it (bit rot, a bad copy, a sync tool), and show
which scans have a verified backup copy.

## Background

- The library stores `size`, `mtime` and a SHA-256 `content_hash` per file and marks files missing
  (`crates/flexdrum-library/src/schema.rs`, `files` table; `content_hash` in `import.rs`). The hash
  is used for relinking moved files, not for verification.
- The hash covers the whole file, including settings written into a 3F. When Flexdrum saves new
  settings into a 3F the hash legitimately changes, so the library must update it on its own writes.
- Raw scans are expensive to redo (hours of scanner time, and the film ages); detecting damage
  while a backup still has a good copy is the whole point.

## Implementation ideas

- Record a `verified_at` time and a `last_written_by_flexdrum` hash per file; every Flexdrum write
  updates both.
- Background check: re-hash files not verified in N days (default 90), throttled, only on AC power
  and when the volume is mounted. A changed hash with no Flexdrum write is "changed outside
  Flexdrum"; same size and mtime but a different hash is "possibly damaged".
- Pixel-level check for 3F/TIFF: hash the image data separately from the metadata, so an outside
  metadata edit (exiftool, Photoshop) reads as "metadata changed", not damage.
- Backup locations: the user adds one or more backup folders; the check finds each file's copy by
  hash and reports scans with zero, one or more verified copies.
- Library > Archive health: counts, a list of problems with Reveal, and "restore from backup" that
  copies the good copy back after confirmation.
- `flexctl library verify` for scripting and cron.

## Open questions and risks

- Hashing a large archive takes hours and wears spinning disks; throttle and spread it over weeks.
- Cloud-synced folders may download files to hash them; skip placeholder files and say so.

## How to test

- Unit: flip one byte in a fixture scan; the check reports "possibly damaged". Edit only XMP; it
  reports "metadata changed". Save settings through Flexdrum; it reports nothing.
- Unit: backup folder with one good and one damaged copy; restore picks the good one.

## Acceptance criteria

- A one-byte change in any library file is reported within one check cycle, Flexdrum's own saves
  never raise a false alarm, and each scan shows how many verified backup copies exist.

## Done

Implemented (2026-12-06):

- Schema 2 (`schema.rs`, migration adds columns, so old libraries upgrade in place after the usual
  `library.v1.bak`): `files.verified_at`, `files.fixity` (`ok`, `damaged`, `metadata`, `changed`),
  `files.pixel_hash` (renamed `files.scan_data_hash` in schema 4, so it does not share a name with
  the round-trip `exports.pixel_hash`); table `backup_files` (path, size, mtime, hash).
- `crates/flexdrum-library/src/fixity.rs`. `hash_file` reads a file once and returns the whole
  SHA-256 and the scan data hash (digest over the digests of IFD0's strips, so a metadata editor
  moving strips does not change it). `Library::verify_fixity(opts, cancel, progress)` re-hashes
  files never verified or not verified for `due_days` (least recently verified first, optional
  byte budget); `fixity_problems`, `fixity_summary`, `accept_current`; `add_backup_folder`,
  `remove_backup_folder`, `scan_backups`; `ScanRow` gained `fixity`, `verified_at` and
  `backup_copies`.
- Classification: same hash is verified; different hash with the same size and mtime is
  "possibly damaged"; otherwise the scan data hash decides "metadata changed" (same) or "changed
  outside Flexdrum" (different). A problem stays flagged until the user accepts the file.
- No false alarm on Flexdrum's saves: `refresh_file` (called after every save) and import record
  the new hash, scan data hash and `verified_at`. A check ignores a file written in the last 30
  seconds or changed while it was read, and only writes its result while the row still has the
  hash and mtime it read, so a save that lands during a check wins.
- Cloud placeholders (macOS dataless files) and files on an unmounted `/Volumes/<name>` are
  skipped and reported, never read or marked missing.
- Library view > Archive health (sidebar): files checked and the oldest check, backup copy counts
  (none, one, more), the files that need a look with Show in Finder and "accept as it is now",
  Check all files (progress in the sidebar, Stop button, runs in the background), backup folders
  (add, remove). The selected scan's details show Verified and Backups.
- `flexctl library verify [--all] [--days N] [--budget-gb N] [--backups]` (exit 2 when anything is
  wrong, for cron), `flexctl library backups [--add DIR] [--remove DIR]`, `flexctl library accept
  SCAN`.
- Tests: flipped byte (possibly damaged, file and mtime untouched), metadata-only edit, rewritten
  file, Flexdrum save raises nothing, missing file, due interval, byte budget and cancel, backup
  copies (good and damaged copy, cached hashes, folder removal), a version 1 database upgrading
  with its rows; UI `tests/ui/archive-fixity.txt`.

Restore and the problems filter (2026-12-25, issue 593):

- `crates/flexdrum-library/src/restore.rs`, `Library::restore_from_backup`: copies the backup to a
  temporary file beside the scan while hashing it, reads the written file back and hashes it
  again, and only when both match the recorded hash puts it in place. A copy that no longer
  matches is passed over and the next one is tried. Works on damaged and changed files, not on
  missing ones (relinking finds those).
- The replaced file is never deleted: it stays beside the scan as `NAME.before-restore`. On any
  error, or when the scan's file changed meanwhile, the file stays as it was.
- The restored file gets its recorded modification time, and the cached view and focus map made
  from the scan are dropped, because a file damaged in place kept the good file's cache key.
- App: a restore button in the archive list and in the details of the selected scan, a sheet that
  asks first, and a refusal while the scan is open. `flexctl library restore SCAN`.
- `Filter::problems_only`: **Problems only** in the Library sidebar, `flexctl library list
  --problems`.

## Decisions

- Library hash of record instead of a separate `last_written_by_flexdrum` column: Flexdrum's
  writes already update `content_hash`, so one recorded hash serves both and cannot drift.
- Pixel-level check hashes IFD0 only: the corrected preview (IFD1) and the thumbnail tag are
  regenerated from the settings on every Flexdrum save, so they count as metadata.
- Throttling is a per-run byte budget plus "due" selection (default 90 days, `fixity_days` in the
  library's meta), oldest first, so a cron job spreads a large archive over weeks. No sleeping
  inside a run.
- The app checks on request (Check all files) and flexctl is the scheduler; no automatic run at
  launch, so a spinning disk is never woken unasked.
- A verified backup copy is a file under a backup folder whose hash equals the library's recorded
  hash, so a damaged copy never counts, and a file accepted after a change loses its old copies.
- Backup files are only hashed when their size matches a library file; hashes are cached by
  path, size and mtime.

## Follow-ups (deferred)

- Only run on AC power (needs a power-state API per platform).
- A settings control for the interval.
