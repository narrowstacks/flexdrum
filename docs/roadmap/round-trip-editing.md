# Round-trip editing from exports

Status: done-partly (first slice: open with, `flexctl`, in-app Update Export; the Lightroom plugin and a manual Lightroom check are open) | Size: M | Group: Files and formats
Depends on: library-management, non-tiff-export

Implemented (2026-12-06): exports of a scan on disk record their source scan and setting; opening
such a file in Flexdrum opens the scan with that setting; Update Export (File menu, Scan tab,
`flexctl update-export`) rewrites the file in place and keeps the metadata other programs added.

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

## Done

- Opt-in: **Settings, Output, Round-trip editing, "Link exports to their scan"** (`link_exports`
  in `settings.json`), off by default. Off, exports are exactly what they were before this
  feature: no `flexdrum:` link properties, no AVIF sidecar, no packet added to a scan without a
  roll, and the library records nothing about them. Opening a file with no link behaves as it
  always did. Everything below describes the on state.
- Link in the file (`crates/flexdrum-imaging/src/roundtrip.rs`): exports from the app, `flexctl
  --export` and `flexctl convert` write a block of properties in Flexdrum's XMP namespace
  (`FLEXDRUM_NS`): `RoundTrip` (format version), `SourceScan` (library id), `SourceHash` (SHA-256
  of the source file, the library's content hash), `SourceDataHash` (SHA-256 of its scan data only,
  which stays the same when settings are saved into the scan, #903), `SourceEncoding` (`sqrt16` or `gamma2`; scan data is compared only
  between files with the same encoding), `SourcePath`, `Setting` (the setting as a
  base64 binary plist, the same blob a history step holds), `ExportSettings` (JSON: format, bits,
  quality, long edge, sharpening, output space, rounding, compression), `ExportSize` and
  `Exported`. TIFF, JPEG, PNG and WebP carry the packet inside the file. AVIF (the encoder writes
  no XMP) gets `name.avif.flexdrum.xmp` beside it. DNG exports are not linked. An export of a
  scan without a roll now carries an XMP packet too (it did not before), because the link lives
  there.
- Finding the source (`flexdrum-library`, `roundtrip.rs`): by library id when the file's hash or
  path agrees (ids differ between libraries), then by content hash, then by scan data hash, then by
  path; a file at the recorded path the library does not know is added to it. A file that holds
  another scan now (saved over the source) is passed over. `SourceLookup::{Found, Unregistered,
  Different, Missing}`.
- Safety: the library keeps a hash of each export's image data as Flexdrum wrote it (`exports`
  table, schema 3; `roundtrip::pixel_hash` hashes TIFF strips, the JPEG scan, PNG IDAT chunks and
  WebP image chunks). An update compares the file against it: a metadata edit (Lightroom keywords)
  leaves the hash alone and the update goes ahead; a changed picture, or no record on this
  machine, asks first (sheet: Cancel, Save as New File, Replace Anyway) and `flexctl` refuses
  without `--force`.
- Update in place (`roundtrip::update_export`): renders to a hidden temp file beside the target
  and renames it over the target, so a failure keeps the original; copies the file's permissions;
  refuses when the new pixel size would differ from the recorded one (a crop or rotation change;
  export as a new file instead). The new file's XMP is the old packet with only the `flexdrum:`
  properties replaced (`merge_xmp`, quick-xml; other namespaces, attributes and padding are kept
  byte for byte), so keywords, ratings and other apps' fields survive.
- App: opening an export (Open, drop, Open With, macOS open-document events) opens its source
  scan and loads the setting as one history step ("From export name"), then links the document to
  the file. The Scan tab gets a Linked export section (Update Export, show, unlink) and File >
  Update Export. A missing source scan opens a sheet naming the file and its hash, with Find Moved
  Files and Locate Scan. The Mac app bundle declares TIFF, JPEG, PNG, WebP and AVIF as document
  types with Alternate rank (an editor, not the default handler).
- One export path (`crates/flexdrum-library/src/export.rs`, #229): the app's single, batch and
  update exports, `flexctl --export` and `flexctl update-export` all write, link (when "Link
  exports" is on, or `--link`), read the file back (`verify::check_written`) and record it in
  the library the same way. Batch exports link and record since; single, update and `flexctl`
  exports are read back since. The batch's move-source-to-Trash option stays batch only.
- `flexctl export-info FILE` (what an export records, whether its source is found, whether it is
  still as Flexdrum wrote it) and `flexctl update-export FILE [--source 3F] [--setting
  library|export] [--force]`.
- Tests: `roundtrip.rs` unit tests (update keeps foreign XMP and changes pixels for TIFF, JPEG,
  PNG and WebP; metadata edits leave the pixel hash alone), `tests/roundtrip.rs` in imaging
  (XMP merge, every format records its origin, refused size change, oversized setting) and in
  the library (lookup by id, hash and path; export state), `tests/ui/round-trip.txt` (export,
  keyword planted by "another program", update, open the export after a relaunch, edited-elsewhere
  sheet, missing source sheet).

## Using it with Lightroom Classic and Capture One

Turn on Settings > Output > Round-trip editing > Link exports to their scan first (it is off by
default), then export from Flexdrum (an export of a scan on disk carries the link) and import that
file into the catalog. `flexctl convert --export FILE --link` links one export without the setting.

- Lightroom Classic: Preferences > External Editing > Additional External Editor > Choose, pick
  `Flexdrum.app`, format and color space as the export's. In the Library, Photo > Edit In > Flexdrum,
  and choose **Edit Original** (not Edit a Copy: a copy is a new file Lightroom made, with no
  link). Flexdrum opens the source scan with the setting the export was made with. Change it,
  choose File > Update Export, and Lightroom sees the file change; its keywords, rating and other
  catalog metadata (in the file's XMP, or in its catalog) stay. Lightroom's Metadata > Save
  Metadata to File writes them into the file; Update Export keeps them.
- Capture One: right-click the image > Open With > Other... > Flexdrum.app, then Update Export
  and Reload in Capture One.
- Anything else that can "open with" an application works the same way; so does
  `flexctl update-export photo.jpg` from a script (it uses the library's current setting of the
  scan, `--setting export` re-renders the setting stored in the file).

## Decisions

- Identifier: library id, content hash and path together, and the first two only count when one
  of them agrees with the library, since ids repeat across libraries. The hash is the library's
  whole-file hash, so a library built on another machine finds the same scan; the path covers a
  3F that was saved after the export (its hash changed). The scan data hash then tells that 3F from
  another scan saved over it.
- Where the link lives: XMP in the Flexdrum namespace for formats that can carry a packet, a
  sidecar named after the whole file (`frame.avif.flexdrum.xmp`, not `frame.flexdrum.xmp`, so
  exports of one frame in two formats do not share one) for AVIF. No EXIF or IPTC fields: other
  apps would copy them around.
- The setting is stored in the file (base64 plist), not only in the library, so an export carries
  its look to another machine; above 24 000 base64 characters (a JPEG's XMP is limited to 64 KB)
  it is left out and the library's history supplies it.
- "Edited outside Flexdrum" is judged by a hash of the encoded image data, kept in the library, not
  by file hash or timestamp: Lightroom rewrites XMP into the file and changes both, and a
  metadata edit is exactly what an update must keep. No record (another machine, a reset library)
  counts as unknown and asks.
- Metadata kept: only `flexdrum:` properties are replaced; every other XMP property stays as the
  other app has it, including ones Flexdrum's roll metadata also writes (a caption edited in
  Lightroom wins over the roll's). EXIF and IPTC blocks come from Flexdrum's fresh render.
- Dimensions never change: an update that would resize (new crop, rotation) is refused with a
  message. The new file is built beside the old one and renamed over it.
- Lightroom: no plugin. A documented Edit In / Open With route, the app opening an export given
  as a file path or an OS open event, `flexctl` and the in-app Update Export are the first slice.
- The setting an update renders is the document's current one (the app) or the library's current
  setting of the scan (`flexctl`); opening an export loads the setting stored in it as a new
  history step, so the library keeps both.
- Opt-in, off by default: the link is a behavior change to every export (extra XMP, a sidecar for
  AVIF, a packet on exports that had none), and many users never round-trip. The setting stays
  in the app's `settings.json` with the other export choices.
- Links already in files are always honored: turning the setting off only stops new links.
  Opening a linked export (Edit in Flexdrum), Update Export, `flexctl export-info` and
  `flexctl update-export` do not look at the setting, and Update Export keeps writing the link
  into the file it updates, so a file never loses its link by accident (Unlink in the Scan tab
  does that on purpose). Updates still record the new image data hash in the library, which is
  what lets the next update tell a retouch from a metadata edit.
- `flexctl` follows the app's setting (it reads `link_exports` from the config folder's
  `settings.json`; off when the file or key is missing), and `--link` on `--export` forces it on
  for one call. There is no `--no-link`: off is the default and the setting is the way to change it.
- The Info.plist document types stay. They are Alternate rank, so Flexdrum is never the default
  handler and only shows in Open With and Edit In lists; they do not change any export, and
  without them Open With greys Flexdrum out for the very files a user links. Registration is
  not gated on the setting (an app bundle cannot follow a preference).
- Registered as an editor (Alternate rank) for the formats Flexdrum writes, in the Mac app
  bundle's Info.plist; never the default handler.

## Follow-ups

- A Lightroom plugin (Export Service or Publish Service) and a Capture One recipe; Lightroom's
  "Edit In" with Edit a Copy cannot work without one, because the copy has no link.
- Manual check of the Lightroom Classic and Capture One round trips with keywords and a rating
  (the file side is tested with a planted XMP edit only).
- Keep IPTC and EXIF blocks other apps added (only XMP is merged); AVIF exports lose foreign
  metadata on update since the encoder writes none and the sidecar is ours.
- DNG exports are not linked. Exports (single, batch, `flexctl` scans) link only when the
  source is a file; exports of unsaved scans and previews carry no link.
- Library view: list a scan's exports (the `exports` table has them) and show linked exports
  that changed on disk.
- Linux and Windows: the app opens a path given on the command line; "open with" registration
  (`.desktop` file, registry) is not done.
- Update a whole folder of exports at once (`flexctl update-export` takes one file).
