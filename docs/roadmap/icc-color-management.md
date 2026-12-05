# ICC color management

Status: planned | Size: L | Group: Image processing and color
Depends on: nothing for output conversion; theme-and-icons is unrelated but display matching
touches the viewer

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
