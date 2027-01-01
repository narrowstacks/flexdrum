# Strict FlexColor-compatible 3F output (keep it possible)

Status: done-partly | Size: M | Group: Files and formats
Depends on: golden-reference-tests

## Goal

Guarantee, permanently, that Flexdrum can write 3F files FlexColor 4.8 opens exactly like its
own, and read every 3F variant in the wild, while new features live in Flexdrum-only metadata.

## Background

- Format: `docs/re/3f-format.md` (writer checklist §12, reader checklist §11, binary settings
  §7.3 and §7.4, real-file validation §14).
- Done (2026-12-05, branch `feat/3f-compat`):
  - Binary settings layout settled from the decompile and the owner's real FlexColor 4.8.13 file
    (§7.3): DotColor binary bytes are XML indices 0..3 and 7..10; the 0x5D8 bool is OptimizeBW
    (binary only, default true); of the six chars at 0x224 the first three are GradationSliders
    and the rest are unused; profile VRefNum/ParID are the XML FileSpecification values (Input,
    RGB, CMYK order); ColorCorr is written in XML order (same memory walk); the curve tail is the
    editor's selected point (-1). Re-encoding the real file's XML settings reproduces its 0xB4C5
    tag byte for byte (all 200000 bytes).
  - 0xB4C5 writer (`SettingsList::to_binary`) for the strict flavor behind a maximum
    compatibility option, off by default: `SaveOptions::binary_settings` with
    `ScanDocument::save_with`, `flexctl convert/scan --flexcolor --max-compat`. A real file
    re-saved this way has FlexColor's 0xB4C5 bytes exactly.
  - Reader: every 0xB4C5 body version FlexColor 4.8 reads (version gates of `ReadFrom`), and
    legacy 0xB4C0 as the last fallback (`SettingsList::from_legacy`). The binary decode now also
    fills profiles, DotColor, GradationSliders, dust and the description's capture fields under
    FlexColor's XML keys; on the real file every decoded key equals the XML value.
  - Strict preview IFDs use FlexColor's size rule (`CalcPreviewResize`: divisor
    `max(w, h) / 800 + 1` rounded up to even), 596 x 739 for the real file as FlexColor wrote.
    Strict ImageWidth/ImageLength are SHORT below 16384, as FlexColor writes them.
  - §12 contract test (`crates/fff-format/tests/flexcolor_compat.rs`): re-parses strict
    files with its own TIFF parser and checks every rule, the IFD0 and preview tag/type lists
    against the real file's, and (with `FLEXDRUM_REAL_3F` set) the byte-exact re-encode, binary vs
    XML agreement and the preview rule on the real file.
- Done earlier: strict tag set (NewSubfileType 0 in IFD2, no PlanarConfiguration), `Flavor`
  `FlexColor`/`Flexdrum`, 0xC519 read/write, Photoshop-resaved import, TIFF `v << 2` samples.
- FlexColor's own limits that a strict file must respect: total size <= 2 GiB and raw line count
  < 65501 (`Scan` checks, §5.1); 32-bit offsets. Strict saves past them are refused.
- Photoshop's 3F plugin only accepts paths containing `.FFF` (§9).
- Frame numbers: 3F stores the frame id; custom frame ids in FlexColor are reused after delete
  (`docs/re/frames-and-holders.md` §4). Flexdrum's `ProfileStore` ids are stable and never
  reused (`crates/flextight/src/profiles.rs`), which fixes this for files Flexdrum writes.

## Follow-ups

- Done: Settings > Output has "Maximum FlexColor compatibility" (`max_flexcolor_compat`, off by
  default); it makes the app's strict FlexColor 3F saves (`save_selected`) write 0xB4C5. Batch
  and Flexdrum 3F saves never write strict files.

- Validate the other real FlexColor 3F files the owner has, ideally one with non-default
  ColorCorr, DotColor or curves and one with several settings: this would confirm those orders by
  data and not only by the decompile.
- Binary-only fields (FilmMidpoint/ShadowComp/HighlightComp, OptimizeBW, UnitCm, ExtendedWhite,
  curve selection) are not kept when reading a file that only has 0xB4C5 or 0xB4C0; they are
  written with FlexColor's defaults. Keep them if such a file ever turns up with other values.
- 0xB4C0 is tested only with a synthetic version 1 body; no real file has been seen.
- Non-ASCII setting or profile names: the binary string encoding is not determined (we write
  UTF-8); check against a FlexColor file with such a name.
- Scans under about 600 px get a thumbnail smaller than 300 px (we never upscale); FlexColor's
  `CResize` may upscale. Irrelevant for real scans.
- `AdaptHiresDimensions` may halve the dimensions before the preview divisor under a memory
  budget that is not traced; for the real file both give the same size.
- FlexColor writes the private tag payloads before IFD0 and the strip (§14); we write the strip
  first. Readers do not care; match it only if a tool turns out to.
- Final check on an old Mac running FlexColor 4.8 (32-bit, macOS 10.14 or earlier).

## Implementation ideas

- Refuse or split when a strict save would exceed 2 GiB or 65500 lines, with a clear message
  pointing to Flexdrum flavor or BigTIFF export (refusing is done).
- Always use the `.fff` extension for 3F saves.
- Flexdrum-only data (fine rotation, dust masks, engine params, provenance) goes under the
  `Flexdrum` plist key and is dropped from the strict flavor. Document every key in
  `docs/re/3f-format.md` or a new `docs/flexdrum-metadata.md`.

## Open questions and risks

- Only one real FlexColor 3F has been validated so far; the owner has more. Validate all of them
  (set `FLEXDRUM_REAL_3F` and run the `flexcolor_compat` test for each).
- FlexColor 4.8 only runs on old Macs (32-bit i386/PPC, so macOS 10.14 or earlier, inferred); the
  final check needs such a machine or VM.

## How to test

- Unit: binary settings fixtures (current and version 1 bodies, legacy 0xB4C0), binary round
  trip, model settings through the binary form.
- Contract: `cargo test -p fff-format --test flexcolor_compat`, with
  `FLEXDRUM_REAL_3F=/path/to/scan.fff` for the real-file checks.
- Golden: write strict files from the owner's real scans, diff the tag structure against
  FlexColor's originals with `flexctl inspect`.
- Manual (needs old Mac): open strict files in FlexColor 4.8; previews, settings, crops, frame all
  appear as for FlexColor's own files.
  - 2026-12-30: Aaron confirmed that strict files from Flexdrum open in the latest Windows version
    of FlexColor. Still to compare with FlexColor's own files: previews, settings, crops and frame.

## Acceptance criteria

- Every real FlexColor 3F the owner has opens with its settings, including binary-only ones.
- Strict files pass the §12 contract test and open in FlexColor 4.8 without warnings.
