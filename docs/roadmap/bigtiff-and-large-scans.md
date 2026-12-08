# BigTIFF and large scans (memory and file-size limits)

Status: done (follow-ups listed) | Size: M | Group: Files and formats
Depends on: nothing; multi-pass-and-oversampling increases the need

Implemented (2026-12-05):

- BigTIFF writer and reader (`crates/fff-format/src/tiff.rs`): `TiffKind::{Classic, Big}`,
  header 43 with 8-byte offsets, 20-byte IFD entries, LONG8 strip tables. `tiff::write` picks
  BigTIFF when the estimated file passes 4 GiB minus a 16 MiB margin, classic otherwise;
  `write_as` forces a kind and refuses classic files that cannot fit before writing anything.
  The reader opens both and reads strips straight into samples (no second full-size byte copy).
- Strips of about 1 MB (`tiff::strip_rows`) for plain TIFF exports. 3F files keep FlexColor's single
  strip in both flavors while FlexColor can open them; a Flexdrum flavor 3F past FlexColor's
  limits (2 GiB or 65501 lines, `document::exceeds_flexcolor_limits`) is written in ~1 MB strips,
  and as BigTIFF past 4 GiB. The FlexColor flavor refuses both limits.
- Banded export (`develop::develop_bands`, `develop::orient_bands`): TIFF and linear TIFF exports
  render 16 MiB bands with the engine's context rows (`Engine::margin`, the USM half width), so
  the pixels equal the whole-image render (tested for every rotation and mirror, classic with USM
  and color noise, and a modern gray engine). Measured: exporting a 0.96 GB scan raised peak RSS by
  5.3 % (was about three extra full-size copies).
- Dust repair in banded exports (#85): the repair's growth and fill passes carry a mark's effect
  down a scratch or a column of blots without bound, so no fixed context makes a band repair like
  the whole scan. Exports find the repair's patch (`repair::Patch`, only the pixels it writes) on
  the whole scan, then patch and grain-filter each band.
- Whole-scan dust mask at a bit per pixel (#115): the repair holds its marks as `repair::Marks`
  (one bit per pixel plus the state of each marked pixel), FlexColor's detector writes them
  without a full-size mask, and brush edits apply to them directly. The grain filter runs in
  place, and every band but the last has the same size (the first takes its spare context rows
  below), so macOS's allocator reuses one band's freed buffers for the next instead of keeping
  both resident. Measured with Classic dust and grain on
  (`export_with_dust_repair_stays_near_the_scan_size`, now held to 25 %): an 80 Mpx scan adds
  16 % to peak RSS (was 49 to 53 %), a 160 Mpx scan 10 to 11 % (was 34 %); export time is
  unchanged or slightly shorter. Output pixels are bit-identical.
- Auto dust detector (#174): marks the compact mask directly (no full-size byte mask or speck
  map), runs its band filters (the speck search's Gaussians, the scratch averages) a row at a
  time on a thread each, reads density from the scan instead of a band copy, builds the line
  search's 800 dpi copy straight from the scan, and frame detection resamples without a
  full-height intermediate. An 80 Mpx Auto export adds 48 to 51 % to peak RSS (was 133 to
  187 %), 160 Mpx 27 to 31 % (was 56 to 76 %); export time unchanged within noise. Masks are
  bit-identical.
- Auto's working planes in pages of their own (#186): macOS's allocator keeps a freed large block
  resident to reuse for a request of about its size, so Auto's stages (frame detection's work
  copy, the noise levels' crop, each band's filters and line search planes, the speck ring)
  each added their own buffers to the peak. They now live in `helpers::Pages` (anonymous pages
  through `memmap2`, unmapped on drop; small ones stay on the heap), as do the shared Gaussian
  blur, the `Marks` bit plane and the texture fill's sums; the speck ring is counted before it is
  filled and merged with the scratches without a second `Marks`, and frame detection sorts
  indices in place. The line search's `strongest` updates the shallow family's slopes in place
  and blurs the roughness only once both families are done. Measured on a 10-core, 16 GB M-series
  Mac (`export_with_auto_dust_stays_near_the_scan_size`, now held to 35 %): an 80 Mpx Auto export
  adds 29 to 32 % to peak RSS (was 48 to 51 %), 160 Mpx 18 to 21 % (was 33 to 35 %); export time
  unchanged within noise. Masks, candidates, lines and exported files are byte-identical.
- Pre-scan estimate (`crates/flexdrum/src/batch.rs`): the scan estimate panel warns when a TIFF
  will be BigTIFF and when the batch needs more than half the machine's memory (every finished
  scan stays open, the largest one counted twice).
- Tests: BigTIFF round trips in both byte orders (plain and Deflate, multi-IFD), decode with the
  `tiff` crate and `tiffinfo` when installed, size-based kind choice, strip layout past FlexColor's
  limits, banded render equality. Ignored: a streamed 4.3 GB BigTIFF write (`cargo test -p fff-format --test bigtiff --release
  -- --ignored`) and the export peak-memory check (`cargo test -p flexdrum-imaging --test
  large_exports --release -- --ignored`).

## Follow-ups

- Auto exports (#186) still add about 30 % to peak RSS at 80 Mpx and 19 % at 160 Mpx, over
  Classic's 16 % and 10 %. What is left is Auto's fixed working set (frame detection's work copy,
  about 50 MB, the noise levels and one band's filters), the export's render bands landing on top
  of what the texture fill leaves, and the allocator's small-block regions (about 55 MB resident
  after a scan with tens of thousands of specks). Next, if it matters: frame detection without a
  separate density copy, and the texture fill's per-piece buffers.

- Quarter-turn exports still hold one full-size output image (the turned rows are only known once
  every input band is rendered), so they peak at about twice the scan. Fix with tiled TIFF output
  or a two-pass write through a temporary file.
- The viewer, the 3F save previews and `ScanDocument::render` (used by the app outside exports)
  still work on whole images; opening a scan still holds it fully in memory. Measure the app's
  real peak with a 2.6 GB scan once the 848 produces one.
- Check whether FlexColor's `CImageFileDirectory::GetLine` reads multi-strip IFD0s; if it does,
  write ~1 MB strips in every Flexdrum flavor 3F.
- Float32 output (HDR merges, linear DNG float) is not implemented; when it is, it goes through the
  same writer and picks BigTIFF on its own.
- Confirm Photoshop and Affinity open our BigTIFF exports (libtiff's `tiffinfo` and the `tiff`
  crate do).

## Goal

Write files over 4 GiB (BigTIFF) and keep memory bounded for the largest scans, so no scan size
the 848 can produce fails at save time or exhausts RAM.

## Background

- FlexColor caps a 3F at 2 GiB total and fewer than 65501 raw lines (`docs/re/3f-format.md` §5.1,
  confirmed); classic TIFF offsets are 32-bit (4 GiB).
- Sizes on the 848 (computed from `docs/resolution-and-improvements.md`, 16-bit RGB = 6 bytes/px,
  7992 px across at take 1):
  - 35 mm at 8000 dpi: 7992 x about 11300 lines, about 0.54 GB;
  - 6x17 at native 3200 dpi: 7992 x about 21400 lines, about 1.0 GB;
  - 6x17 with vertical oversampling to 8000 dpi (if exposed): about 53500 lines, about 2.6 GB,
    over FlexColor's 2 GiB cap;
  - float32 RGB (HDR merges or linear DNG float) doubles these: 6x17 at 8000 dpi vertical is about
    5.1 GB, over 4 GiB.
  So BigTIFF matters for float/HDR output and anisotropic oversampling, not for ordinary scans.
- Memory: the app holds the linear scan plus a downscaled view (`Doc.view` in the workspace) and
  renders exports from the full image; several full-resolution copies of a 1 GB scan at once is
  plausible today (inferred from the code structure, measure it).

## Implementation ideas

- `crates/fff-format/src/tiff.rs`: generalise offsets to u64 with a `TiffKind::{Classic,
  Big}` writer (header 0x2B, 8-byte offsets, 20-byte IFD entries). Choose Big automatically when
  the estimated size exceeds 4 GiB minus margin; Classic otherwise for compatibility.
- Reader support for BigTIFF too (opening our own exports).
- Strips of about 1 MB instead of one strip, so readers can stream (FlexColor writes one strip;
  keep that only for the strict 3F flavor).
- Streaming export: render and write in row bands (the classic pipeline is per line by design;
  USM needs `h` lines of overlap), so peak memory is the scan plus one band.
- Memory budget: estimate before scanning (`width * lines * 6`) and warn when it exceeds a share
  of physical RAM; on 32 GB machines everything above fits, on 8 GB machines a 2.6 GB scan with
  copies may not.
- The 3F Flexdrum flavor stays classic TIFF; scans that would exceed 2 GiB are saved Flexdrum-only
  with a note that FlexColor cannot open them.

## Open questions and risks

- BigTIFF support in target apps: Photoshop, Affinity and libtiff-based tools read it; some older
  tools do not. Make it automatic only above 4 GiB.

## How to test

- Unit: BigTIFF header/IFD encoding, read back with our reader and with `tiffinfo` (libtiff) when
  available in CI.
- A synthetic 5 GB float image written in bands with peak RSS measured (run as an ignored test,
  `cargo test -- --ignored`, not in the default suite).

## Acceptance criteria

- Exports above 4 GiB succeed and open in Photoshop; peak memory during export stays below scan
  size plus 25 %.
