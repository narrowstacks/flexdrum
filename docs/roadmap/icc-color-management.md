# ICC color management

Status: done-partly | Size: L | Group: Image processing and color
Depends on: nothing for output conversion; theme-and-icons is unrelated but display matching
touches the viewer

Phase 1 implemented (2026-12-05): converted, profile-tagged TIFF exports from the 848 input
profile (or a labeled stand-in) to sRGB, Adobe RGB, ProPhoto, Display P3 and gray gamma 1.8/2.2,
chosen in Settings.

Phase 2 implemented (2026-12-05): the color-managed viewer. The screen shows the export's pixels
converted to the display profile, so what you see is what exports; see "What was done (phase 2)".

## Goal

Tag and convert output like FlexColor (scanner input profile to Adobe RGB, sRGB, ProPhoto, Gray
or CMYK), display previews color-managed, and fix the gaps FlexColor had.

## Background

`docs/re/image-pipeline.md` §II.5 (confirmed unless noted):

- Input profile for the 848: `vendor/profiles/Flextight X1 848 & 646.icc` (scnr, RGB to Lab, v2,
  A2B0/1/2 mft2, 17-point grid, 515-point TRCs). Settings use placeholders `.dp:` (scanner
  device profile) and `.dfR:`/`.dfC:`/`.dfG:` (user default output).
- Corrected 14-bit RGB is treated as device RGB of the input profile and converted with the
  profile's default intent (perceptual for all shipped profiles); 14-bit is shifted to 16-bit for
  ColorSync and back.
- Gray: luma `0.2125R + 0.7154G + 0.0721B` then a synthesized gray profile whose gamma is fitted
  (1.2 to 3.0) to the input profile's L*.
- CMYK fallback without ColorSync is naive (`C = (16383 - R) >> 6`, `K = min`, `C,M,Y -= K/20`).
- Soft proof world uses ColorSync intent 2 (Saturation) for three of four legs; whether intended
  is unclear (inferred bug). No black point compensation is possible in that API.
- The embedded profile is the output profile when converting, else the input profile.
- Proprietary profile: the 848 ICC belongs to Hasselblad and must stay out of the repo, like the
  firmware (`crates/flextight/src/firmware.rs` approach: user points at their FlexColor install).

## What was done (phase 1)

- CMS: Little CMS 2.20 through the `lcms2` crate (6.3) with its `static` feature, which always
  compiles lcms2-sys's vendored C source with `cc` (no pkg-config, no system dylib). Chosen over
  `moxcms` (pure Rust, already in the lockfile through `image`) because moxcms has no black point
  compensation (commented out in 0.8.1), which the modern-engine follow-up wants, and lcms2 is the
  reference CMM for v2 mft2 Lab-PCS profiles, CMYK and every intent. Verified: an x86_64
  `flexctl` (`--target x86_64-apple-darwin`, run under Rosetta) links the x86_64 `liblcms2.a`
  statically and writes a byte-identical export to the arm64 build.
- `crates/flexdrum-imaging/src/icc.rs`:
  - `InputProfile`: the scanner profile. `locate` tries `$FLEXDRUM_INPUT_PROFILE`, extra folders,
    then the system profile folders a FlexColor install uses (`~/Library/ColorSync/Profiles`,
    `/Library/ColorSync/Profiles`, one subfolder deep; `spool\drivers\color` on Windows; the
    usual ICC folders on Linux), matching `Flextight X1 848 & 646.icc` or the Windows name
    `Flextight_X1_848_646.icc` in any letter case. Without one it uses `approximate()`, Flexdrum's
    own scanner-class profile named "Flexdrum approximate scanner RGB (not a measured profile)".
    It has sRGB colorimetry on purpose: the unmanaged viewer already shows the classic engine's
    output as sRGB, so without FlexColor installed the export matches the screen.
  - `OutputSpace { Unconverted, Srgb, AdobeRgb, ProPhoto, DisplayP3 }` for color documents and
    `GrayOutput { Unconverted, Gamma18, Gamma22 }` for gray ones, in `ColorOptions` with the
    input profile. `Unconverted` is FlexColor with ColorSync off: pixels as developed, the source
    profile embedded.
  - `Source`: the classic engine's output is device RGB of the input profile (FlexColor); Print
    and Flat output is treated as sRGB, the space they were tuned in (`develop::color_source`).
  - `Conversion`, cached per (input profile hash, source, output) in a process-wide map. RGB goes
    through FlexColor's `<< 2` into the CMM and back (rounded), with the input profile's header
    intent (perceptual for the 848) and no BPC. Gray uses a 16384-entry LUT.
  - Gray: `fit_gray_gamma` ports `GrayProfile`/`GrayDiff` (gamma 1.2 to 3.0 in 0.05 steps,
    least squares in L* over v = 0..65280 step 256). The 848 profile fits 1.9. The synthesized
    scanner gray profile is the gray source for the classic engine; Print and Flat gray use an
    sRGB-curve gray profile.
  - Output profiles are built by lcms (D65 Adobe RGB with gamma 563/256, D50 ProPhoto gamma 1.8,
    P3 with the sRGB curve, D50 gray), written as v2.1 with Flexdrum names ("Flexdrum Adobe RGB
    (1998) compatible", ...) and a fixed header date, so exports are reproducible.
- TIFF: `ExportOptions.color` (default Adobe RGB and Gray gamma 2.2; `flexcolor()` is
  unconverted) converts each band and embeds the profile in tag 34675. 3F files (both flavors),
  linear exports and `write_plain` carry no profile.
- App: Settings > Output has Color space and Gray choices and a Scanner profile row (name, where
  it came from, "Choose scanner profile..." which validates and copies the file to
  `<config>/Profiles/Scanner input.icc`, and a reset button for that copy). The approximate
  profile shows a warning. Exports use them; `debug_state` prints a `color:` line.
- flexctl: `--output-space`, `--gray-output`, `--input-profile`, and `flexctl profile FILE` prints
  a TIFF's embedded profile.
- Tests: identity and round trips, neutrals and white/black per space, gamut ordering, gray fit
  and conversion, locating by name, reproducible profiles, export pixels equal render plus
  conversion, no profile in 3F IFDs. With the real profile present (`FLEXDRUM_VENDOR_DIR` or the
  git-ignored `vendor/`, skipped otherwise), 15 patches match ColorSync (`sips --matchTo`) within
  3 levels of 8 bits (most within 1). UI: `tests/ui/color-management.txt`.

Finding: through the 848 profile, R=G=B is not neutral. Perceptual A2B0 gives a* about -6 to -8
and b* +5 to +7 in the midtones (ColorSync agrees), so an image balanced to R=G=B on Flexdrum's
unmanaged screen comes out green-yellow in a converted export. FlexColor showed the same data
through the profile on screen, so users balanced against it. Phase 2 does the same: the managed
viewer shows that cast, so a neutral on screen is neutral in the export.

## What was done (phase 2): color-managed viewer

- Pipeline (`render::ViewColor`, `render::render_view`): the downscaled view (`VIEW_SIDE`) is
  developed, converted with the export's own `Conversion` (same cache, same `<< 2`, intent and
  rounding; `Format::color_options` applies the export format's sRGB or gray rules), then
  converted from the conversion's embedded profile to the display profile by
  `icc::DisplayTransform` (relative colorimetric with BPC, 16-bit in, 8-bit BGRA out, cached per
  (source profile, display) pair, rows shared over the cores; the export conversion is now
  threaded the same way, which also speeds exports). With `Unconverted` the source profile (the
  scanner's or sRGB) goes to the display. A source equal to the display profile is the identity.
- Display profile (`crates/flexdrum/src/display.rs`): `$FLEXDRUM_DISPLAY_PROFILE` (a file or
  `srgb`), else a file chosen in Settings > Viewer (kept where it is, since calibration software
  rewrites it), else on macOS the window's `NSWindow.colorSpace` ICC data (objc2 through the
  window's `raw-window-handle` NSView; GPUI's crates already pull these in), else sRGB. GPUI's
  `CAMetalLayer` has no color space, so macOS shows its pixels unmatched: they must be display
  values. The profile is looked up again when the window moves or is activated, so it follows the
  window to another screen; a new profile re-renders the selected document and its "before".
- Applied to: the viewer, the before/after split, the filmstrip and crop thumbnails (cut from the
  render), the densitometer loupe picture (from the render), and the live scan (frames, smear and
  backdrop; the Shimmer tint stays developed colors). Densitometer readings still use the raw
  linear data.
- Histogram and clipping overlays count output-space values (what the export holds), whether or
  not the display is managed.
- One pass (issue #19): the viewer now joins the export's conversion and the display transform
  into one Little CMS transform (`icc::ViewTransform`, the export's leg as a device link), counts
  the histogram from an output-space subsample and makes the clipping map only when an overlay
  asks. Exports are unchanged. See `docs/perf/view-render-one-pass.md` for accuracy against an
  exact conversion of the export and timings.
- Settings > Viewer > Color: "Show images as they export, matched to the display" (default on;
  off shows developed pixels unconverted, as before, for comparison) and the display profile row
  (name, origin, choose a file, back to the screen's). `debug_state` prints a `view color:` line.
- Speed (Apple M4, 2400 x 1600 view, real 848 profile, Adobe RGB out, release build): 20.5 ms
  per render before (develop, upload, histogram, clipping), 59.5 ms with an sRGB display and
  61.9 ms with a P3 display (export conversion about 17 ms, display transform about 18 ms).
  `render::tests::view_render_time` (ignored) measures it. `lcms2-sys` is built at opt-level 3 in
  dev builds.
- Tests: sRGB output on an sRGB display is the identity (and Little CMS's own sRGB as the display
  stays within 1 level), gray to neutral, sRGB red on a P3 display, viewer pixels equal the 16-bit
  TIFF export read back and converted to the display through its embedded profile (classic,
  Print and gray; Adobe RGB, sRGB and unconverted; P3 and sRGB displays), the unmanaged display
  and the output-space histogram, and with the vendor profile the viewer matches ColorSync's
  sRGB patches within 4 levels and shows R=G=B's green cast. UI: `tests/ui/viewer-color.txt`.

## Custom output profiles (2026-12-07)

- `OutputSpace::Custom(id)` and `GrayOutput::Custom(id)` name an RGB or gray ICC file loaded with
  `OutputSpace::custom(path)` / `GrayOutput::custom(path)` (`CustomProfile::load`). Loading checks
  the color space (RGB or gray), the class (display, output, color space or input) and that Little
  CMS can convert to it; the file's bytes are what gets embedded.
- Decision: the choice is a `Copy` enum variant keyed by the bytes' hash, with the loaded profiles
  in a process-wide list, so `ColorOptions` and its many struct literals did not change. The hash
  only lasts for a run: the app keeps a copy of the file in the config folder (`Profiles/Output
  RGB.icc`, `Output gray.icc`) and loads it again when the settings are read.
- Decision: resizing in linear light needs a tone curve, so a custom profile's neutral axis is
  fitted to sRGB's curve or a power law (whichever is closer) when it loads.
- Decision: conversion uses the source profile's intent like the built-in spaces (perceptual, no
  black point compensation); intent and BPC per profile stay a follow-up.
- AVIF stays sRGB and gray documents in formats without gray get sRGB, whatever the custom
  profile; DNG is not converted. Settings says so under the profile rows.
- `flexctl --output-profile` and `--gray-profile` take the same files.

## Follow-ups

- Library grid: its thumbnails are stored as developed 8-bit RGB without their engine, so they
  are not converted; store the source (or the output-space thumbnail) to manage them.
- Display tiles at zoom beyond the view (zoom-and-pan follow-up) go through the same
  `ViewColor::show`.
- Change notifications: macOS posts `NSWindowDidChangeScreenProfileNotification` when the profile
  of the current screen changes (calibration); today that is picked up at the next move or
  activation.
- Intent and BPC options: FlexColor parity (perceptual, no BPC) for classic, relative colorimetric
  plus BPC for the modern engines; validate visually.
- CMYK through a real profile (and reading old settings with Mode 4 and no profile); custom
  output profiles are done (below).
- Per-setting output profiles from FlexColor's `RGBProfile`/`GrayProfile`/`InputProfile` keys
  (placeholders `.dfR:`, `.dfG:`, `.dp:`); today the choice is an app setting.
- Modern engines: a linear working space from a matrix fit of the scanner profile instead of
  sRGB.
- Linear exports: tag with a linear scanner profile once one exists. DNG color matrices are
  done (`InputProfile::linear_matrix`, dng-output).
- Soft proof world (the display leg from a proof profile, e.g. CMYK or a printer), and
  FlexColor's Saturation-intent quirk if parity needs it.
- Golden comparison of classic exports against FlexColor TIFFs written with ColorSync on.
- Import the profile with the firmware during onboarding (firmware-import-onboarding).

## Implementation ideas

- Crate choice: `lcms2` (Little CMS bindings) handles v2 mft2 scnr profiles, all intents and BPC,
  and builds on macOS, Windows and Linux. Pure-Rust `qcms`/`moxcms` are options if C deps are a
  problem (check mft2 Lab-PCS support first).
- `crates/flexdrum-imaging/src/color.rs` grows `OutputSpace { AdobeRgb, Srgb, ProPhoto,
  DisplayP3, Gray(gamma), Cmyk(profile), Custom(path) }` and a cached `Transform` keyed by
  (input, output, intent, bpc).
- Classic engine: replicate FlexColor (perceptual, no BPC) for compatibility; expose intent and
  BPC as options defaulting to FlexColor's behavior for classic, relative colorimetric + BPC for
  the modern engines (inferred better for scans; validate visually).
- Modern engines work in linear light and do not use the scanner profile's tone curves the same
  way; give them a linear-RGB working space (Rec.2020 or ProPhoto linear) derived from a measured
  or matrix-fitted scanner characterisation (`Proposed`: fit a 3x3 from the ICC's A2B at mid-gray).
- Viewer: convert the rendered preview from output space to the display profile (GPUI shows sRGB
  by default; on macOS read the window's display profile through `NSScreen.colorSpace`; on
  Windows/Linux default to sRGB with a preference to choose a profile).
- Embed the output profile in TIFF (tag 0x8773) and DNG; never in the 3F IFD0 (FlexColor does not).
- Grayscale: port the gamma fit exactly for classic.
- CMYK: support only through a real profile; drop the naive fallback (keep it only to read old
  settings that set Mode 4 without a profile).

## Open questions and risks

- Matching FlexColor exactly needs ColorSync's CMM behavior; lcms2 may differ by a level or two.
  The golden tests set the tolerance.
- Licensing of the vendor ICC: users must supply it; ship a fallback matrix profile of our own
  (clearly labeled approximate) so the app works without FlexColor installed.

## How to test

- Unit: round trips (sRGB to sRGB identity), known patches through the 848 profile compared with
  values from ColorSync on a Mac (`sips` or a tiny Swift script run once to make fixtures).
- Golden: not applicable to IFD1, which FlexColor writes without ICC conversion (the IFD2 to
  IFD1 match is already 0.03 levels with USM ported). Compare exports against FlexColor TIFFs
  instead.
- Offscreen UI: export with each output space, inspect the embedded profile tag in `state` or with
  `flexctl inspect`.

## Acceptance criteria

- TIFF exports carry a correct embedded profile and open with matching colors in Photoshop.
- Classic engine output matches FlexColor's real IFD1 within the golden tolerance.
- The viewer is color-managed on macOS (wide-gamut displays show Adobe RGB output correctly).
