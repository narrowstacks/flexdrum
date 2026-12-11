# Small ideas and FlexColor 4.8 limitations to fix (Proposed)

All items here are Proposed and size S unless noted. "C" = confirmed in docs/re or code,
"I" = inferred.

## Image pipeline

1. **8-bit output truncates.** (Done: `Rounding8` in `document.rs`. `ScanDocument::export_tiff`
   rounds by default; `ExportOptions::flexcolor()`, `write_plain` (parity tools) and
   `flexctl --flexcolor` truncate; `flexctl --rounding truncate|round|dither` picks explicitly.
   Dither is the ordered Bayer 8x8 kind, unbiased and reproducible. Default is plain rounding: no
   texture in flat areas. The app exports 16-bit only, so it has no control for this.) Gray8/RGB8 use `v >> 6` with no rounding or dither
   (`docs/re/image-pipeline.md` §I.6, C). Round to nearest in the classic engine's Flexdrum mode and
   offer ordered/blue-noise dither for 8-bit exports; keep truncation for strict FlexColor
   matching. Test: ramp export, histogram has no missing codes and no banding.
2. **USM color factors only affect the preview pane.** `USMColFactor` changes the USM preview
   but never the saved output (`image-pipeline.md` §II.2.7, C). Either implement them for real in
   Flexdrum sharpener or hide them; never show a control that does nothing to the file.
3. **Live vs 3F sharpening differ by 120.** A live scan adds 120 to USMAmount, reprocessing a 3F
   does not (§II.2.2 step 5, C). Show the effective amount and use one rule in Flexdrum.
4. **Lightness quirks.** Negative Lightness does nothing; L above about 101 overflows the uint8
   control value (§I.5.3, C). Clamp the UI range to what works; in a future "Classic (fixed)"
   mode, implement negative lightness.
5. **Dead controls.** `GradationSliders` are dead in 4.8.13 (§I.1, C); read and preserve the key,
   never expose it.
6. **Negative curve constant 0x4000 instead of 16383** (§I.4.3, C). Keep for exact classic
   matching; note in code.
7. **B&W negatives: average channels for less noise.** Gray output uses Rec.709 luma weights on
   device RGB (§I.6, C). For B&W film the three channels see the same silver image, so an equal
   average lowers noise by up to sqrt(3) compared with one channel (I: assumes uncorrelated
   channel noise; measure). Offer "B&W: average channels / green only / luma".
8. **Naive CMYK fallback** (§II.5.3, C). Remove it; CMYK only through a real profile
   (`icc-color-management.md`).
9. **Soft proof intent** is Saturation in three of four legs, probably unintended, and no black
   point compensation (§II.5.2, I). Use relative colorimetric + BPC for soft proof in Flexdrum.

## Scanning and driver

10. **Defect columns only fixed at take 1.** `RemoveCCDImprint` runs only when take == 1
    (`docs/re/scan-flow.md` §4.4, C). At takes 2 to 4 a defective column is binned into an output
    column and stays uncorrected (I: may show as a faint line). Map defect columns to binned
    columns and interpolate at every take. (Done: `window_bad_columns` in
    `crates/flextight/src/lines.rs`, FC-CAL-05.)
11. **Higher-resolution previews at no extra scan cost.** FlexColor downsamples the take-4
    1998 px line to 666 px (`scan-flow.md` §1.3, C). Keep 1998 px for crop precision and
    detection (see `preview-cache.md`).
12. **Accept "Hasselbl" INQUIRY vendor.** (Done: `Model::from_inquiry` accepts `Hasselbl` for the
    848 only and logs it; tests in `model.rs` and `sim.rs`.) FlexColor's IOKit matching includes `Hasselbl`, but its
    scanner layer then rejects anything but `Imacon` (`docs/re/scsi-commands.md` §2, C), and the
    Flexdrum copies that with a test (`crates/flextight/src/model.rs`
    `rejects_hasselbl_vendor_like_flexcolor`). If a Hasselblad-branded 848 reports `Hasselbl`
    (I: unknown whether any do), it would be refused for no protocol reason. Accept it when the
    product string is "Flextight 848" and log it.
13. **Never write flash or registration.** Registration gates nothing in the scan path
    (`docs/re/scanner-lifecycle.md` §5, I by exhaustive search) and writes a flag into the
    scanner; the flash-defaults fallback (§2.5) destroys factory focus data. Keep both out of the
    Flexdrum entirely; see `scanner-state-backup.md`.
14. **Scan time and size estimate before scanning.** (Done: `batch.rs` `PlannedJob::estimate`,
    `estimate_batch`, `OutputFormat`; shown in the Scan section (batch total) and per job in
    Batch, with a warning past the 3F limits. The time model (`batch::timing`, integration time
    from `f848::INTEGRATION`) is inferred and needs calibrating on hardware.) Show output pixels, file size, estimated
    time (from take, lines and measured line rate) and whether the strict 3F limits (2 GiB,
    65500 lines) are exceeded. Size: S.
15. **Detect holder on insertion.** FlexColor reads the code only at preview time
    (`docs/re/frames-and-holders.md` §2.4, C). Watch scanner status while idle and read the strip
    after a change, if the 848 reports insertion (I: unverified). See `device-enumeration.md`.

## Holders and files

16. **Correctable standard holder offsets.** FlexColor saves standard frame data and then
    discards it on load, so a user cannot correct a standard offset (`frames-and-holders.md` §3.6,
    §4, C). Allow per-unit overrides of standard holder offsets, stored separately from the
    built-in table.
17. **Virtual holder code overflow** (`GetFreeVirtualHolderID` returns 0x1000 after 2048 virtual
    holders, colliding with physical codes, §3.1, C). Already avoided by `ProfileStore`'s stable
    u32 ids; keep a test that codes never enter the physical range.
18. **QuickLook thumbnails for .fff on macOS** (M). (Done, see `docs/quicklook.md`: thumbnail and preview extensions in the app bundle, ad-hoc signed only.) FlexColor wrote a Finder thumbnail
    (`gWritePlatformThumbnail`, `docs/re/3f-format.md` §5.2, C); a QuickLook thumbnail extension
    reading tag 0xC51A or IFD1 restores that on modern macOS for any 3F, ours or FlexColor's.
19. **Lossless compression for exports.** (Done: Deflate + predictor 2, 16-bit aware, in
    `tiff.rs` via `flate2` (already in the lockfile through `tiff`). `ExportOptions.compress`
    defaults on for Flexdrum exports, off for `ExportOptions::flexcolor()`; Settings > Output has
    "Compress"; `flexctl --no-compress`. 3F files are never compressed. ZSTD not done.) TIFF exports with Deflate + horizontal predictor (or
    ZSTD where supported) roughly halve 16-bit files (I: typical for film scans). Never for the 3F
    IFD0: FlexColor's reader expects uncompressed data (`3f-format.md` §11, C).
20. **Photoshop-resaved 3F low bits.** Files resaved by the 3F plugin have low bits 0 or 3 from a
    15-bit round trip (`3f-format.md` §14, C). Already imported; mask the two low bits when reading
    to avoid a tiny bias, and note it in the import log.

## Docs and housekeeping

21. `crates/flextight-transport/src/windows.rs` points to `docs/transport.md`, which does not
    exist. Write it (transport per OS, ASFireWire notes, Windows IOCTL plan) or fix the reference.
    (Done: `windows.rs` no longer points to it; the notes live in the crate's README and
    `windows-backend.md`.)
22. `docs/roadmap.md` has its own short "Planned" list; replace it with a link to
    `docs/roadmap/ROADMAP.md` so there is one source of truth. (Done: the stub that pointed to
    `roadmap/ROADMAP.md` has been removed.)
23. `docs/re/scanner-lifecycle.md` (dark 180 lines) and `docs/re/scan-flow.md` (dark 60 lines,
    `DarkCalLines` default 0x3c) disagree; settle it from the decompile or on hardware.
24. Document `CFilmDetector`, `CImageData::AutoCrop` and the `3fBleed`/`CropOption` preferences in
    a new `docs/re/auto-crop.md` before implementing `auto-frame-detection.md`.
25. Accessibility: keyboard focus order for all panels and accessible labels for icon-only buttons
    (VoiceOver on macOS) once GPUI exposes accessibility (check gpui-kit support). Size: M.
