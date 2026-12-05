# Non-TIFF export formats and export presets

Status: planned | Size: M | Group: Files and formats
Depends on: icc-color-management (profiles), file-name-presets, roll-cataloging-and-metadata
(metadata), dng-output (separate item, linked from the same dialog)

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
