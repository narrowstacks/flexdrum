# ICC color management

Status: done-partly | Size: L | Group: Image processing and color
Depends on: nothing for output conversion; theme-and-icons is unrelated but display matching
touches the viewer

Phase 1 implemented (2026-12-05): converted, profile-tagged TIFF exports from the 848 input
profile (or a labeled stand-in) to sRGB, Adobe RGB, ProPhoto, Display P3 and gray gamma 1.8/2.2,
chosen in Settings. The viewer is not color managed yet; see Follow-ups.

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
through the profile on screen, so users balanced against it. Until the viewer is managed, exports
from the real profile will not match the screen for the classic engine.

## Follow-ups

- Color-managed viewer: convert the rendered preview from its source (input profile or sRGB) to
  the display profile (`NSScreen.colorSpace` on macOS, sRGB elsewhere with a preference). Needed
  before the real 848 profile's exports match what users see; also the live scan and thumbnails.
- Intent and BPC options: FlexColor parity (perceptual, no BPC) for classic, relative colorimetric
  plus BPC for the modern engines; validate visually.
- CMYK through a real profile (and reading old settings with Mode 4 and no profile); custom
  output profiles (`OutputSpace::Custom(path)`).
- Per-setting output profiles from FlexColor's `RGBProfile`/`GrayProfile`/`InputProfile` keys
  (placeholders `.dfR:`, `.dfG:`, `.dp:`); today the choice is an app setting.
- Modern engines: a linear working space from a matrix fit of the scanner profile instead of
  sRGB.
- Linear exports: tag with a linear scanner profile once one exists. DNG color matrices are
  done (`InputProfile::linear_matrix`, dng-output).
- Soft proof world, and FlexColor's Saturation-intent quirk if parity needs it.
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
