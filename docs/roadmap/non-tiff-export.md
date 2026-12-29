# Non-TIFF export formats and export presets

Status: done-partly (follow-ups listed) | Size: M | Group: Files and formats
Depends on: icc-color-management (profiles), file-name-presets, roll-cataloging-and-metadata
(metadata), dng-output (separate item, linked from the same dialog)

Phase 1 implemented (2026-12-05): an export format choice (TIFF, JPEG, PNG 8/16-bit, WebP, AVIF,
DNG) in Settings > Output, the app's Export command and `flexctl --export`, with the output
profile embedded, optional long-edge resize and output sharpening. JPEG XL, HEIF, presets, batch
export and metadata are follow-ups.

## What was done (phase 1)

- `crates/flexdrum-imaging/src/export.rs`: `Format { Tiff, Jpeg, Png, WebP, Avif, Dng }` (label,
  extension, depths, limits), `OutputSharpening { Off, Low, Standard, High }`, `ExportSpec {
  format, bits, quality, long_edge, sharpening, dng_content }` and `ScanDocument::export(path,
  spec, opts)`, which shares `ExportOptions` (color, 8-bit rounding, TIFF compression) with the
  TIFF export.
  - Pipeline: the banded render, converted to the output space as for TIFF, streamed a band at
    a time (#349); then resize (separable Lanczos3 in linear light, through the output profile's tone
    curve: sRGB curve, Adobe RGB 563/256, ProPhoto 1.8, gray gammas, the fitted scanner gamma
    for unconverted classic output; never enlarges; dpi scaled so print size stays); then output
    sharpening (unsharp mask in output pixels, sigma 0.5/0.6/0.7, amount 0.35/0.6/1.0); then
    quantization. 8-bit samples use `Rounding8` (round by default, ordered dither as an option);
    16-bit PNG maps 14 bits to the full 0..65535 range (TIFF keeps FlexColor's `<< 2`).
  - A full-size TIFF without sharpening is exactly `export_tiff_with` (banded, byte-identical,
    tested). Resize and sharpening run on bands (`Banded` keeps the overlap rows the filter reads
    across a band edge) and TIFF, PNG and JPEG write each band as it comes, so they hold no
    full-size copy. WebP and AVIF hold the output as 8-bit RGB: libwebp's simple API and ravif
    take the whole picture.
  - Profiles: JPEG APP2, PNG iCCP, WebP ICCP (libwebp's simple output rewrapped as VP8X + ICCP +
    VP8), TIFF tag 34675. AVIF: ravif writes no colr box for sRGB and states sRGB in the AV1
    sequence header, and has no ICC or other primaries, so AVIF exports are always converted to
    sRGB (macOS reads them as "sRGB IEC61966-2.1").
  - Gray documents: one gray channel in TIFF, JPEG and PNG with the gray profile; WebP and AVIF
    have no gray, so gray goes out as equal RGB channels on sRGB's curve (`GrayOutput::Srgb`,
    a new gray target not offered in the gray menu) tagged sRGB.
  - Limits checked before rendering: JPEG and AVIF 65535 px a side, WebP 16383.
  - PNG also carries pHYs (dpi), a Software tEXt and the provenance JSON as a Description iTXt;
    JPEG carries JFIF density.
  - DNG (merged from `dng-output.md`): `Format::Dng` calls `ScanDocument::export_dng` with the
    spec's `dng_content` and the scanner profile; resize, sharpening and conversion do not apply.
- `icc.rs`: `Tone` and `Conversion::tone()` (the tone curve of converted pixels),
  `GrayOutput::Srgb`, `icc::output_profile(space)`.
- Dependencies (new, `flexdrum-imaging`):
  - `jpeg-encoder` 0.7.1 (pure Rust port of libjpeg's encoder; MIT/Apache-2.0 plus the IJG
    notice "based in part on the work of the Independent JPEG Group", now shown in About).
    4:4:4 from quality 90 up, 4:2:0 below; standard Huffman tables, since optimized ones make
    the encoder hold every block of the image (#349: same pixels, files 3 to 7 % larger on a real
    scan).
  - `png` 0.18.1 (already in the lockfile through `image`).
  - `libwebp-sys` 0.14.5 (MIT; compiles libwebp's vendored C with `cc`, static, no system lib).
  - `ravif` 0.13.0 / `rav1e` 0.8.1 (BSD, pure Rust, already in the lockfile). rav1e's x86_64
    assembly needs `nasm`, so only aarch64 builds enable ravif's `asm` feature (a target-specific
    dependency); Intel builds use rav1e's Rust paths (slower AVIF). `nasm-rs` enters the lockfile
    as rav1e's build dependency.
  - `image` 0.25 as a dev-dependency only (jpeg, png, webp decoders) for independent round trips.
  - Workspace `Cargo.toml`: `opt-level = 3` for `rav1e` and `libwebp-sys` in dev builds.
  - Checked: `cargo check --target x86_64-apple-darwin -p flexdrum-imaging` (builds libwebp's C
    for x86_64, rav1e without asm) and the arm64 build with asm.
- App: `AppSettings.export` (an `ExportSpec`) and `export_rounding`. Settings > Output has an
  Export group: Format (`pref-format-tiff|jpeg|png|webp|avif|dng`) with a note per format, Bit
  depth for TIFF/PNG (`pref-bits-8|16`), Quality for lossy formats (`pref-quality-less|more`,
  10 to 100 in steps of 5), 8-bit samples Round/Dither (`pref-rounding-*`), Long edge (Full size,
  1600, 2048, 3000, 4096, 6000: `pref-size-*`), Output sharpening (`pref-out-sharpen-*`), DNG's
  Negatives row (`pref-dng-scan|positive`) and TIFF compression for TIFF. The Export command
  (Cmd/Ctrl E, now labeled "Export...") suggests the format's extension and runs in the
  background; `export_to(path)` is the same without the dialog. `debug_state` prints an
  `export:` line. The action keeps its id `ExportTiff` so saved shortcut overrides still apply.
- flexctl: `--export FILE` with `--export-format tiff|jpeg|png|webp|avif|dng` (default: the
  extension), `--export-bits`, `--quality`, `--long-edge`, `--output-sharpening`; color and
  rounding options are shared with `--tiff` (`export_options`), DNG uses `--dng-content`.
- Tests (`export.rs`): extensions and depths, long-edge sizes, `full16`, resize keeps flat areas
  and averages in linear light, sharpening, PNG 8/16 exact pixels and profile, JPEG/WebP close
  to the render with the profile in sRGB and ProPhoto, gray documents per format, resized and
  sharpened TIFF/JPEG/PNG sizes and scaled TIFF dpi, full-size TIFF equals the banded export,
  WebP container layout, AVIF decoded by macOS ImageIO (`sips`, skipped elsewhere) within 4
  levels of the sRGB render, size limits, DNG equals `export_dng`. Decoding uses the `image`
  crate (zune-jpeg, png, image-webp). App: settings round trip. UI:
  `tests/ui/export-formats.txt` (chooses each format, exports, checks each file's signature).

## Follow-ups

- JPEG XL: done (#484) through `jxl-sys` (MIT or Apache-2.0; it vendors libjxl, BSD, and builds
  it with cmake, a C++ compiler and libclang for bindgen). `jxl.rs`: 8 or 16-bit, gray or RGB,
  the export's ICC profile embedded, EXIF and XMP boxes; quality 100 is lossless (the exact
  samples of a 16-bit PNG), lower qualities use libjxl's quality to distance mapping and code in
  XYB. `verify` decodes the whole file. Built-in preset Archive JPEG XL (16-bit lossless,
  ProPhoto). The encoder takes the whole picture, like WebP and AVIF.
- HEIF/HEIC through macOS ImageIO (`CGImageDestination`), macOS only.
- AVIF: 10/12-bit input (`encode_raw_planes_10_bit`) from the 14-bit render, Display P3 via CICP
  12 (needs a colr box ravif does not write) or an ICC `prof` box; install `nasm` in release CI
  so the Intel slice gets rav1e's assembly; encode on workers for big images (it is slow).
- Lossless WebP option (libwebp `WebPEncodeLosslessRGB`), JPEG progressive and chroma choice.
- Named export presets: the model is done (#484): `flexdrum_library::presets` with four output
  kinds (Edited image, 3F file, Raw, Raw negative), built-ins (Web JPEG, Print TIFF, Flat positive,
  Raw DNG, Raw negative DNG, 3F, FlexColor 3F) and the user's own under `export_presets` in
  `settings.json`; `flexctl --export-preset NAME` and `flexctl presets`.
- Export sheet (#484): File > Export... (Cmd/Ctrl E) opens a sheet with the presets (Settings'
  own choices first), the four kinds, format, bit depth, quality (typed or quick picks), size
  (full, long edge, short edge, percent, fit in a box, typed), sharpening and color space, a
  live result line, Save as Preset and Delete Preset (`workspace/export_sheet.rs`, rules in
  `export_draft.rs`); the sheet opens on the preset used last. Raw and Raw negative write a DNG
  or a linear 16-bit TIFF (`ExportSpec::linear`, `dng::export_linear_tiff`; the positive tagged
  with a linear sRGB profile). Batch export picks any non-3F preset; old `export_preset`
  choices map to Settings, Web JPEG, Raw (negative) DNG and Flat positive. UI test:
  `tests/ui/export-sheet.txt`. Several presets per export
  (#584): a checkbox per preset (`export_draft::Picks`), written through the batch exports' list;
  not for a 3F. UI test: `tests/ui/export-several.txt`.
- Size limits beside long edge and percent: short edge and a W x H box (`ExportSpec::short_edge`,
  `fit`); every limit set applies and the smallest result wins.
- Batch export of selected filmstrip documents: done (#193) as File > Export Marked with
  Normal, Preview and DNG (`workspace/batch_export.rs`), one at a time beside the scanner queue,
  each export read back (`flexdrum_imaging::verify`) before an opt-in move of its source 3F to
  the Trash. Several presets per run (#584): the source goes
  to the Trash after its last export, and stays if one failed. Still open: parallel exports with a memory cap, library
  selections, and `flexctl export FILES...`.
- Metadata: EXIF/XMP/IPTC from roll and frame (`roll-cataloging-and-metadata.md`); JPEG has no
  provenance yet (PNG has it as iTXt).
- Memory: WebP and AVIF still hold one 8-bit output-size image; neither encoder takes rows.
- Output sharpening presets by medium (screen, matte, glossy) and print-size resizing (size at a
  ppi, short edge, megapixels, percent).
- Batch scans still save 3F only; an "also export" choice per batch.

## Goal

Export to JPEG, JPEG XL, PNG (8 and 16-bit), AVIF/HEIF and possibly WebP, with control of quality,
bit depth, color space and ICC embedding, resizing and output sharpening, saved as named export
presets and applied to many documents in one batch.

## Background

- FlexColor wrote TIFF (and JPEG through its save options, `CSaveOptions` in `re/decomp`,
  undocumented), with 8-bit output truncated (`docs/re/image-pipeline.md` §I.6).
- Flexdrum exports corrected 8/16-bit TIFF and linear 16-bit TIFF
  (`ScanDocument::export_tiff`, `export_linear_tiff`, `write_plain` in `document.rs`). DNG is a
  separate planned item (`dng-output.md`).

## Implementation ideas

Formats and crates (all must build for macOS universal, Windows and Linux):

| Format | Crate | Notes |
|---|---|---|
| JPEG | `jpeg-encoder` (pure Rust) or `mozjpeg` | 8-bit only; quality, chroma subsampling 4:4:4/4:2:0, progressive; ICC via APP2 |
| PNG | `png` | 8 and 16-bit, iCCP chunk, eXIf chunk |
| JPEG XL | `jpegxl-rs` (libjxl) | 8/16-bit and float, lossless option; good archival lossless alternative to TIFF |
| AVIF | `ravif` (pure Rust, 8/10-bit) or `libavif` bindings | 10/12-bit HDR-capable; slow encoder, run on workers |
| HEIF/HEIC | macOS ImageIO only (patents and licenses elsewhere) | optional, macOS-only behind a cfg |
| WebP | `webp` (libwebp) | 8-bit only; low priority |

- Export pipeline: render in 16-bit (or float) once, then per output: optional resize (long edge,
  short edge, megapixels, percent, or print size at a ppi; Lanczos3 in linear light), output
  sharpening (screen / matte / glossy amounts scaled to the output size, independent of capture
  sharpening in `unsharp-mask.md`), conversion to the output color space with the chosen intent,
  then quantise to the format's bit depth with rounding and optional dither (small-ideas item 1).
- Metadata: EXIF/XMP/IPTC from the roll and frame (`roll-cataloging-and-metadata.md`); per preset
  toggles to strip location, strip everything, or keep all.
- Export presets: `ExportPreset { name, format, quality, bit_depth, color_space, intent, bpc,
  embed_icc, resize, sharpen, metadata, name_preset, folder (relative to scan or absolute),
  open_after }`; built-ins: "Web JPEG 2048 sRGB", "Archive JPEG XL lossless 16-bit ProPhoto",
  "Print TIFF 16-bit Adobe RGB", "Flat positive 16-bit" (`flat-positive-output.md`), "Linear DNG"
  (link to `dng-output.md`).
- Batch export: export selected filmstrip documents or library selections with one or several
  presets; jobs go to the CPU queue (`batch-queue.md`), never blocking scanning; parallel across
  cores with a memory cap.
- CLI parity: `flexctl export --preset NAME FILES...`.

## Open questions and risks

- C library dependencies (libjxl, libavif, libwebp) complicate universal macOS and Windows builds;
  prefer pure-Rust encoders where quality is adequate, and vendor-build the rest through their
  `-sys` crates' bundled builds. Verify `lipo` output contains both slices for every linked lib.
- HEIF licensing: only via the OS encoder on macOS.
- Wide-gamut and 16-bit support in viewers varies (AVIF/JXL); presets should say what they are for.

## How to test

- Unit: each encoder round trip (decode with the same or a reference crate) for size, bit depth,
  embedded ICC presence and EXIF fields; resize dimensions; quantisation rounding.
- Golden: a rendered test image exported per built-in preset; decoded pixels within format
  tolerance of the 16-bit render.
- Offscreen UI: select two documents, run an export preset, `expect` two files with the expected
  extensions and names.
- Build: `tools/build-universal.sh` still produces universal binaries with the encoders linked.

## Acceptance criteria

- Every built-in preset produces files that open in Preview/Photos, Photoshop and a browser (for
  web formats) with correct colors and metadata.
- A batch export of 36 frames runs in the background without delaying a concurrent scan.

## Decisions (batch export, #193)

- Exports run beside the scanner queue in their own list (the queue popover's Exports group),
  not as scanner jobs: they are CPU work, and scanner job records stay scanner-only.
- One export at a time: a full-resolution render already uses every core, and one keeps memory
  to one output image.
- Presets map FlexColor's Batch Save: Normal is the export settings as they are (TIFF by
  default, its "save final TIFFs"); Preview is a 2048 px JPEG; DNG is the linear DNG. Layers
  (FC-OUT-11) is not offered.
- Moving the source 3F is opt-in per batch (the box is off every time the sheet opens) and the
  button names it ("Export 2, then move 2 3F files to the Trash"). A 3F goes only after its
  export is written and read back whole (header, picture size, data inside the file); it goes
  to the Trash (Finder's on macOS, `gio trash` on Linux, the Recycle Bin on Windows), never
  unlinked; Windows keeps a 3F that is not on a local drive (no Recycle Bin there). Each move or kept source is named in the export's log line.
- Two documents of one batch that would export to the same name: the second fails instead of
  replacing the first export, whose source may already be in the Trash.
- Batch exports are plain files; they are not linked for round-trip editing (Export to Output
  Folder still is).
