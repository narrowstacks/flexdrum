# Strict FlexColor-compatible 3F output (keep it possible)

Status: done-partly | Size: M | Group: Files and formats
Depends on: golden-reference-tests

## Goal

Guarantee, permanently, that Flexdrum can write 3F files FlexColor 4.8 opens exactly like its
own, and read every 3F variant in the wild, while new features live in Flexdrum-only metadata.

## Background

- Format: `docs/re/3f-format.md` (writer checklist §12, reader checklist §11, real-file
  validation §14).
- Done (this pass): strict output now matches FlexColor's tag set on the real file: NewSubfileType 0
  in IFD2, no PlanarConfiguration in strict IFDs (Flexdrum flavor and plain exports keep it).
  Binary 0xB4C5 settings are read when 0xC519 is absent (`SettingsList::from_binary`, version 11
  bodies only; synthetic-fixture tested). TIFF export writes 16-bit samples as `v << 2` like
  FlexColor's RGB16 and Gray16 handlers; linear export keeps the full-range `v<<2 | v>>12`; the 3F
  raw data path and IFD2 preview encoding (§5.3) are unchanged.
- Done: `Flavor::FlexColor` and `Flavor::Flexdrum` in `crates/flexdrum-imaging/src/document.rs`;
  reading 0xC519 XML settings; Photoshop-resaved 3F import (`flexctl convert --import flexcolor`).
- Gaps found in the code:
  - Legacy 0xB4C0 is not read, and 0xB4C5 bodies other than version 11 are not read (they fall
    back to a default setting with a warning). The binary form has no newer switches (ApplyCurves
    and similar), profile names, or film-curve and dust fields; those stay at defaults.
  - 0xB4C5 is not written (the one remaining golden gap). FlexColor's reader prefers 0xC519, so it
    is optional (§12 step 2), but older FlexColor versions would need it. A byte-exact writer is
    blocked by unconfirmed layout details in §7.3: the DotColor byte mapping, the unknown 0x5D8
    bool, the six `char` fields at 0x224, profile vRef/parID values, and the ColorCorr order.
    Writing a guess risks old FlexColor misreading settings. Needs a real FlexColor 0xB4C5 to
    diff against (the owner's file has one: decode it to settle these).
  - Preview IFD size: Flexdrum uses 1024 px long side; FlexColor's real file had 739 px (about
    1/12 of the scan, §14). FlexColor accepts any size (inferred), but matching it removes doubt.
- FlexColor's own limits that a strict file must respect: total size <= 2 GiB and raw line count
  < 65501 (`Scan` checks, §5.1); 32-bit offsets.
- Photoshop's 3F plugin only accepts paths containing `.FFF` (§9).
- Frame numbers: 3F stores the frame id; custom frame ids in FlexColor are reused after delete
  (`docs/re/frames-and-holders.md` §4). Flexdrum's `ProfileStore` ids are stable and never
  reused (`crates/flextight/src/profiles.rs`), which fixes this for files Flexdrum writes.

## Implementation ideas

- Reader: port `CImageSetting::ReadFrom` binary layout (§7.3) and the legacy 0xB4C0 body (§7.4)
  into `settings.rs` as `SettingsList::from_binary`. Use only for files lacking 0xC519.
- Writer (strict flavor): optionally emit 0xB4C5 too, behind a "maximum compatibility" switch,
  once the 36 ColorCorr ordering is confirmed against a real file.
- A compatibility contract test: for each strict file written, re-parse and check every rule of
  §12 programmatically (tag order, types, counts, alignment, previews present, byte order MM).
- Refuse or split when a strict save would exceed 2 GiB or 65500 lines, with a clear message
  pointing to Flexdrum flavor or BigTIFF export.
- Always use the `.fff` extension for 3F saves.
- Flexdrum-only data (fine rotation, dust masks, engine params, provenance) goes under the
  `Flexdrum` plist key and is dropped from the strict flavor. Document every key in
  `docs/re/3f-format.md` or a new `docs/flexdrum-metadata.md`.

## Open questions and risks

- Only one real FlexColor 3F has been validated so far; the owner has more (project note
  "Real 3F test files"). Validate all of them.
- FlexColor 4.8 only runs on old Macs (32-bit i386/PPC, so macOS 10.14 or earlier, inferred); the
  final check needs such a machine or VM.

## How to test

- Unit: round trip strict write then read for every setting key; binary settings fixtures.
- Golden: write strict files from the owner's real scans, diff the tag structure against
  FlexColor's originals with `flexctl inspect`.
- Manual (needs old Mac): open strict files in FlexColor 4.8; previews, settings, crops, frame all
  appear as for FlexColor's own files.

## Acceptance criteria

- Every real FlexColor 3F the owner has opens with its settings, including binary-only ones.
- Strict files pass the §12 contract test and open in FlexColor 4.8 without warnings.
