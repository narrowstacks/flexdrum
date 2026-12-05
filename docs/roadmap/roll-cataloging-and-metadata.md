# Roll cataloging and metadata

Status: planned | Size: L | Group: Library and workflow
Depends on: library-management (storage), file-name-presets (variables), non-tiff-export (writers)

## Goal

Enter what is known about a roll once (camera, lens, film stock, ISO/EI, development, dates,
location, notes, roll ID) plus per-frame details where they differ, and have it travel with every
scan: in the 3F (Flexdrum metadata), in exported files (EXIF/XMP/IPTC), in file names and in the
library. Includes a film-stock database with presets.

## Background

- FlexColor stores only IPTC-NAA records (tags 0x83BB, 0x8568 and the Photoshop IRB 0x8649) and
  inserts a bare version record when empty (`docs/re/3f-format.md` §6). It has no notion of rolls,
  cameras or film stocks beyond per-preset FilmType and film curves (`docs/re/image-pipeline.md`
  §I.4).
- Flexdrum carries IPTC through unchanged (`ScanDocument.iptc` in
  `crates/flexdrum-imaging/src/document.rs`) and has its own `Flexdrum` key in the 0xC519
  settings plist (`settings.rs`, `ScanMetadata`), which the strict flavor omits.
- Film-specific FlexColor presets exist (all load, `docs/roadmap.md`), which gives a starting list
  of stocks and their classic settings.

## Implementation ideas

Data model (`crates/flexdrum-imaging/src/catalog.rs`, serde, shared by app, CLI and library):

```
Roll { id: RollId (ULID), label: String (user roll number, e.g. "2026-041"),
       camera: Option<String>, lens: Option<String>, format: Option<FilmFormat>,
       stock: Option<StockRef>, iso_box: Option<u32>, ei: Option<u32>,
       development: Option<Development { process, developer, dilution, time, temp_c, push_pull, lab }>,
       shot_from/shot_to: Option<Date>, developed: Option<Date>, location: Option<Place>,
       photographer: Option<String>, copyright: Option<String>, keywords: Vec<String>,
       notes: String }
FrameMeta { roll: RollId, frame_no: Option<String> (edge number, "12A"), date, lens, aperture,
            shutter, location, caption, keywords, rating, color_label }
```

Per-frame values override roll values; unset fields inherit.

Film-stock database:

- `crates/flexdrum-imaging/data/stocks.toml`: name, maker, type (color neg, slide, B&W),
  box ISO, process (C-41, E-6, B&W, ECN-2), formats, aliases ("Portra 400", "KP400"), default
  engine and modern-engine parameters, matching FlexColor preset name if any, discontinued flag.
- User stocks and overrides in the config dir; presets per stock = default film type, engine,
  curve parameters, and default naming abbreviation (`P400`).

Writing:

- 3F Flexdrum flavor: `Flexdrum.Roll` and `Flexdrum.Frame` dictionaries. Strict flavor:
  map caption, keywords, photographer, copyright, date and location into IPTC (FlexColor and
  Photoshop read IPTC), nothing else.
- TIFF/DNG/JPEG etc.: EXIF (`Make`/`Model` = camera, `LensModel`, `DateTimeOriginal`,
  `ISOSpeedRatings` = EI, `FNumber`, `ExposureTime`, GPS), XMP (Dublin Core title/description/
  subject/creator/rights, `exif:`, `photoshop:`, a custom `flexdrum:` namespace for stock,
  development and roll id, and the analog namespaces some tools use, checked first), IPTC IIM
  for older readers. Keep scanner details (Flextight 848) in a separate namespace, never in
  `Make`/`Model`, which describe the camera.
- Use a maintained XMP writer crate if one fits (evaluate `xmp-toolkit` vs writing the small XML
  packet ourselves).

UI:

- A "Roll" panel: pick or create the current roll before or after previewing; all scans and
  crops made while it is active belong to it. Autocomplete from previous rolls (cameras, lenses).
- Frame numbers: auto-increment per crop in scan order, editable; optional OCR of edge numbers
  is out of scope.
- Batch edit metadata for selected documents in the filmstrip.
- Import/export a roll sheet as CSV/JSON (for people who log shots in other apps).

## Open questions and risks

- Location privacy: GPS in exports must be opt-in per export preset.
- Different tools read different XMP namespaces for analogue data; test in Lightroom, Capture One,
  Photo Mechanic and exiftool and document which fields appear where.
- Existing 3F files without a roll: allow assigning them to a roll later (library item).

## How to test

- Unit: inheritance (roll to frame), stock lookup with aliases, XMP/EXIF/IPTC encoding round trips
  (read back with our reader; in CI also with `exiftool` if installed, skipped otherwise).
- Offscreen UI: create a roll, scan two crops on the simulator, `expect` roll and frame numbers in
  `state`; export and inspect tags with `flexctl inspect`.

## Acceptance criteria

- Metadata entered once appears in every scan and export of that roll and is visible in Lightroom
  and exiftool; strict 3F files carry the IPTC subset and still open in FlexColor 4.8.
- The stock database ships with at least the common current and recently discontinued stocks and
  each one maps to sensible engine defaults.
