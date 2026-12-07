# Custom input profile from a target scan (Proposed)

Status: Proposed | Size: L | Group: Image processing and color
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
