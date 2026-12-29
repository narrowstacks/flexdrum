# Custom input profile from a target scan (done-partly)

Status: done-partly | Size: L | Group: Image processing and color
Depends on: icc-color-management, highlight-headroom-calibration (unclipped white patches),
hardware-bring-up-848

## Goal

Let the user scan an IT8.7/1 (transparency) target, or a ColorChecker photographed on slide film,
and build an ICC input profile for their own 848 inside the app, then use it in place of the
FlexColor 848 profile or the approximate stand-in.

## Background

- `crates/flexdrum-imaging/src/icc.rs` loads an input profile from a file (`InputProfile::from_file`),
  locates FlexColor's 848 profile (`InputProfile::locate`), or falls back to a labeled
  approximation (`InputProfile::approximate`). Conversions use Little CMS 2 (`lcms2`, static).
- Each 848 differs (light source age, CCD, filters). A per-unit profile fixes color for positives,
  where the input profile matters most; negatives go through the density engines.
- IT8 targets are mentioned only as a way to check DNG colors (`dng-output.md`); nothing builds a
  profile today.

## Status

Done (#207):

- `flexdrum-imaging/src/it8.rs`:
  - `Reference::parse` reads the CGATS reference file, XYZ fields when present, else Lab.
  - `Grid::sample` averages the central 60 % of each patch in the linear scan. The grid comes
    from the centers of A1, A22, L1, L22, GS0 and GS23.
  - `fit` fits a matrix/TRC model on the profile's device values (the gamma-2.0 encoding of the
    linear scan, as for the 848 profile): per-channel gammas from the gray scale, a weighted
    least-squares matrix, then Levenberg-Marquardt on all 12 numbers for the least Lab error.
  - `Fit::icc` writes an input-class profile with Little CMS. It is v2.1, like every profile
    Flexdrum builds (`icc::finish`), not v4: older CMMs read it.
  - `build` and `errors` compute Delta E 1976 and 2000 (mean, median, p95, max) by reading the
    patches back through the written profile. One color patch in four is held out of the fit.
  - `synthetic` makes a target, its scan and grid from a known scanner model.
- CIE math (Lab, CIEDE2000, Delta E summaries) lives in `flexdrum-imaging/src/cie.rs`, and
  `icc.rs` uses it.
- `flexctl build-profile scan.3f --target it8.txt --grid "x,y x,y x,y x,y" --gray "x,y x,y"
  -o my848.icc` prints the report. `--synthetic` runs it on the built-in synthetic target.
- To use a profile, select it as the scanner profile in Settings > Color.

Done (#295):

- **Scanner > Make Scanner Profile** (`crates/flexdrum/src/workspace/target.rs`): select the
  reference file, drag six marks onto the corner patches in the viewer, and read the held-out
  Delta E 2000 of the new profile next to that of the profile in use. Each change fits again. It
  names the patch with the largest error and counts clipped patches.
- Profiles are saved in `Profiles/Scanner` in the config folder, one file each, and Settings >
  Color > Scanner profile lists them, so there can be one for each film.
- Exports record the name and SHA-256 of the scanner profile that their colors came through
  (`flexdrum:InputProfile` and `flexdrum:InputProfileHash` in XMP, `input_profile` in the
  provenance JSON). Negatives on Print and Flat do not use it, so they record none. A plain file
  (no roll, credit, link or scan provenance) stays without metadata, so it has no record.

Synthetic target (288 patches, noise 0.05 % of full scale, `cargo test -p flexdrum-imaging it8`).
The model recovers gammas 2.08, 1.97 and 2.12 exactly:

| Patches | dE76 mean | dE76 max | dE2000 mean | dE2000 max |
|---|---|---|---|---|
| fitted (222) | 0.04 | 0.13 | 0.03 | 0.16 |
| held out (66) | 0.04 | 0.06 | 0.02 | 0.05 |

The approximate (sRGB) stand-in profile reads the same scan at mean dE2000 above 2.

Open:

- An optional A2B0 LUT for higher accuracy than matrix/TRC.
- The hardware check: an IT8 scan on the owner's 848, compared against the FlexColor 848
  profile. This needs `highlight-headroom-calibration` so the white patches are unclipped. The
  tool has only seen the synthetic target, and the error from which it says that the marks or the
  file are wrong (`BAD_FIT`, 6.0) is a guess until then.

## Implementation ideas

- Target reader: the user picks the target's reference file (the CGATS `.txt` that ships with each
  IT8 batch), then aligns a grid on the scan by dragging its four corner marks. Average the central
  60 % of each patch in linear scanner RGB.
- Fit: a shaper (per-channel 1D curves) plus 3x3 matrix to the reference XYZ for a matrix/TRC
  profile, and optionally a 3D LUT (A2B0 table) for higher accuracy; report mean and max dE2000.
- Write ICC v4 with lcms2 (`cmsCreateProfilePlaceholder`, tags written from Rust), store it in the
  app's profiles folder and select it in Settings > Color. Record the profile name and hash in
  provenance so a file always names the profile it was rendered with.
- `flexctl profile build --target it8.txt scan.3f -o my848.icc` for scripting and tests.

## Open questions and risks

- IT8.7/1 targets are made on specific films (Ektachrome, Fuji); the profile is correct for that
  film and approximate for others. Say so in the UI; allow several profiles, one per film.
- Real profile building has many subtle choices (gamut mapping in the B2A tables, smoothing). Keep
  to A2B only (input profiles do not need B2A) to limit scope.
- Licensing: write the fit ourselves; do not port ArgyllCMS code (AGPL).

## How to test

- Unit: synthetic target from a known matrix plus noise; recovered profile within dE 0.5 of the
  truth on all patches.
- Round trip: render the target scan through the new profile and compare to the reference file.
- Hardware: an IT8 scan on the owner's 848; compare dE against the FlexColor 848 profile.

## Acceptance criteria

- A profile built from a real IT8 scan has a lower mean dE2000 on held-out patches than the stock
  848 profile, and selecting it changes every render and export.
