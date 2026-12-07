# Archive fixity checks (Proposed)

Status: Proposed | Size: S | Group: Library and workflow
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
