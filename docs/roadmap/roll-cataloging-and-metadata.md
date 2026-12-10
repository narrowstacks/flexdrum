# Roll cataloging and metadata

Status: done-partly (follow-ups listed) | Size: L | Group: Library and workflow
Depends on: library-management (storage), file-name-presets (variables), non-tiff-export (writers)

Implemented (2026-12-05), first phase:

- Data model: `crates/flexdrum-imaging/src/catalog.rs`. `Roll` (id in `roll::new_id()`'s format,
  shared with the negative engines' roll fit), `FrameMeta` (per-frame overrides, unset fields
  inherit), `Catalog { roll, frame }` and `Resolved` (the merged values exports write). Stored in
  the Flexdrum flavor of the 3F as `extra["Roll"]` and `extra["Frame"]` of the Flexdrum metadata,
  like `Provenance`; the strict FlexColor flavor drops them and keeps its IPTC as before.
  Rolls persisted as `Rolls/<id>.json` in the config folder (`RollStore`); they now live in the
  library (library-management.md), the JSON files being the fallback. Each scan carries a copy of
  its roll.
- Film stocks: `crates/flexdrum-imaging/data/stocks.toml` (about 60 current and recently
  discontinued stocks: maker, type, box ISO, process, formats, aliases, short name, engine and
  Print contrast) and `stocks.rs` (lookup by name or alias, with or without the maker, search).
  `stocks.toml` in the config folder adds stocks or overrides built-in ones by name. A stock
  suggests the film type and engine ("Use film defaults" in the Roll section).
- Export metadata (`metadata.rs`), only when the scan is on a roll; exports of other scans are
  unchanged:
  - EXIF: Make (first word of the camera) and Model = shooting camera, LensModel,
    DateTimeOriginal, ISO = EI (else box speed), FNumber, ExposureTime, Artist, Copyright,
    ImageDescription (the caption, else the provenance JSON as before), GPS only when "Write GPS
    coordinates" is on (Settings > Output, `flexctl --gps`; default off).
  - XMP: `dc` (description, subject, creator, rights), `xmp`, `photoshop:DateCreated`, `exif`,
    the AnalogExif namespace (`http://analogexif.sourceforge.net/ns#`, the de facto analog schema
    used by AnalogExif and documented for exiftool users: Film, FilmMaker, ExposureNumber,
    RollId, DevelopProcess, Developer, Lab, Scanner...), and `flexdrum:` for the rest
    (`https://github.com/narrowstacks/flexdrum/ns/xmp/1.0/`: FrameNumber, RollId, RollLabel,
    StockType, BoxISO, Camera, Lens, ExposureIndex, push/pull, dates, notes, Provenance). Written by hand (no XMP crate).
  - IPTC IIM (byline, caption, keywords, date, city, copyright) in TIFF (33723) and JPEG
    (Photoshop APP13).
  - Containers: TIFF (Exif/GPS sub-IFDs, XMP tag 700), JPEG (APP1 Exif and XMP), PNG (eXIf and
    iTXt XML:com.adobe.xmp), WebP (VP8X with EXIF and XMP chunks), AVIF (EXIF only; ravif has no
    XMP), DNG.
  - DNG keeps the scanner in Make/Model/UniqueCameraModel: DNG readers pick camera profiles and
    the raw pipeline by those tags, and the data is the scanner's. The camera, lens, EI, aperture
    and shutter go to `flexdrum:` and AnalogExif XMP; DateTimeOriginal, Artist and Copyright stay
    in EXIF.
- App: Roll section in the adjustments panel (`workspace/roll.rs`): step through saved rolls,
  New (carries camera, lens, film, EI over and counts the label on), End; fields for label,
  camera, lens, film (resolved stock shown, or close matches as buttons), EI, next frame, and
  behind "More details" format, developer, lab, date, place, photographer, copyright, notes.
  Camera and lens offer earlier rolls' values. Every crop scanned while a roll is current gets the
  next frame number in batch order; the selected scan's frame number and caption are editable;
  "Put on this roll" assigns the selected and marked filmstrip scans, numbering those without a
  frame in filmstrip order; "Take off roll". Roll edits reach open scans of that roll.
- flexctl: `flexctl roll show|set|sheet|apply|stocks`; `set` edits roll and frame fields on a
  file (FlexColor files need `-o`), `sheet` writes a CSV or JSON roll sheet from scans, `apply`
  writes one onto scans by frame number. `inspect` prints the roll and frame.
- Validation: exiftool and exiv2 were not installed. `crates/flexdrum-imaging/tests/metadata.rs`
  reads every format back with kamadak-exif (dev-dependency) and checks the XMP and IPTC bytes;
  `tools/imageio-metadata.swift` printed macOS ImageIO's view of TIFF, JPEG, PNG, WebP, AVIF and
  DNG exports: all EXIF fields, IPTC and every XMP property above were read (AVIF: EXIF only);
  GPS only in the opt-in export.
- Tests: `tests/ui/roll-metadata.txt` (create a roll, scan two crops, frames 1 and 2 in state and
  in exported JPEGs' XMP; harness gained `expect-file-has`).

### Follow-ups

- Strict flavor: map caption, keywords, photographer, copyright, date and place into the 3F's
  IPTC (FlexColor reads it); today the strict flavor drops the roll entirely.
- Merge an imported file's existing IPTC with the roll's on export instead of writing the roll's
  only.
- XMP in AVIF (needs an `mime`-typed item; ravif cannot).
- Check Lightroom, Capture One, Photo Mechanic and exiftool and document which fields each shows.
- Roll and frame edits are not undo steps.
- Per-frame lens, aperture, shutter, date and rating exist in the model and flexctl but not yet in
  the app; a title field. Roll and frame keywords are edited on the Info tab (2026-12-07).
- Done (2026-12-07): Settings > Output > Credit holds a default byline, copyright and keywords for
  every export (`ExportSpec.credit`, `flexctl --byline --copyright --keywords`). The roll's own
  byline and copyright win; the defaults fill in what it leaves empty, and the keywords are added
  to the roll's and frame's. A scan without a roll still gets them (and so the metadata blocks).
- Done (library-management): rolls live in the library; the JSON files are copied in at start and
  stay the fallback when the library cannot be opened; `flexctl library list --rolls` lists them.
- Map stocks to FlexColor's film presets; per-stock modern-engine parameters beyond contrast.
- File-name variables for roll label, frame number and stock (file-name-presets).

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
  `crates/fff-format/src/document.rs`) and has its own `Flexdrum` key in the 0xC519
  settings plist (`settings.rs`, `ScanMetadata`), which the strict flavor omits.
- Film-specific FlexColor presets exist (all load; see FC-TON-14 to 16 in `docs/flexcolor-feature-parity.md`), which gives a starting list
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
