# BigTIFF and large scans (memory and file-size limits)

Status: planned | Size: M | Group: Files and formats
Depends on: nothing; multi-pass-and-oversampling increases the need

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

- `crates/flexdrum-imaging/src/tiff.rs`: generalise offsets to u64 with a `TiffKind::{Classic,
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
