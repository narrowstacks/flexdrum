# Modern slide engine

Status: done-partly (phase 1) | Size: L | Group: Image processing and color
Depends on: icc-color-management (input profile), custom-input-profile (per-unit IT8 profiles help most here)

## Goal

Develop color and B&W slides (positives) with modern raw-converter techniques instead of
FlexColor's 8-bit levels-and-curves pipeline, offered as the Print and Flat engines for
positives, next to Classic.

## Background

- Positives develop with the classic engine only (`develop::fit_with`). Its gamma-2.0 working
  encoding, per-channel levels and S-curves clip highlights and push hues as they compress
  (`docs/re/image-pipeline.md`).
- A slide is already a rendered image: clear film is white, Dmax black. What it lacks is a
  linear, unclipped path from the film's transmission to the output, white balance done in
  linear light, and soft highlight and shadow ends.
- The negative engines (`negative.rs`) show the pattern: params stored under `FlexdrumEngine`,
  fitted per scan, dropped from the FlexColor save flavor.

## Design

Per pixel, on the scanner's linear 14-bit data (`slide.rs`):

1. Black: subtract a per-channel flare/black level (fitted from the densest image areas).
2. White and balance: divide by a per-channel white (fitted), then the user's balance and
   exposure. White balance happens in the scanner's linear RGB, as raw converters do it in
   camera RGB.
3. Saturation around a luminance estimate, in linear light.
4. Tone: contrast about mid gray, a smooth shoulder above a knee, a shadow toe. Applied to the
   max-RGB norm and the ratios kept: scaling the three channels by one factor keeps
   chromaticity in any linear space, and no channel can clip. A path to white desaturates
   only the last stop before white.
5. Encode as the classic engine does (gamma 2.0, scanner RGB). The output is described by the
   scanner input profile (`icc::Source::Scanner`), so FlexColor's, a named, or a per-unit IT8
   profile converts it downstream with no new plumbing.

Flat output: no contrast, shoulder or toe; the white is raised until at most 0.01 % of samples
clip. For grading elsewhere, like the negatives' Flat positive.

## Phases

1. Core engine (this PR): `SlideParams`, render, auto fit (exposure and white balance from
   scene statistics: a highlight white patch blended with a midtone log gray-world estimate,
   capped), Print and Flat for positives, auto corrections, neutral picker, flexctl.
2. Faded-dye restoration: per-channel gamma in log space fitted so the faded channels' tonal
   spread matches the strongest one, with black and white per channel already fitted. Strength
   slider.
3. Dense-shadow recovery: noise-aware shadow toe (lift only above the dark noise floor),
   better flare estimate, and blending of a second, longer exposure pass where
   `multi-pass-and-oversampling` provides one.

## How to test

- Unit: neutral ramp stays neutral; no channel clips on a saturated, overexposed patch; auto
  balance removes a synthetic cast; Flat clips at most 0.01 %; serde round trip; classic
  settings unchanged.
- Real: the owner's slide scans (`real-3f-test-files`): compare Classic and Print side by side.

## Acceptance criteria

- A slide scan fitted with Print looks at least as good as Classic auto on the owner's sample
  set without manual work, with no clipped highlights and no hue shifts in bright skies.

## Status

Phase 1 (#315): `slide.rs` (`SlideParams`, `SlideEngine`), stored as `EngineChoice::Slide`
under `FlexdrumEngine` (FlexColor's flavor drops it, so FlexColor sees a classic positive).
`develop::fit_with` gives positives the slide engine for Print and Flat, fitted on the pictures
frame detection finds; Auto Adjust refits black and white and keeps exposure, balance and
saturation. The Adjust sliders (exposure, balance, contrast) and the neutral picker go through
the shared `Adjustments`; the Conversion section, Image menu and `flexctl --engine` offer Print
and Flat for positives; positives start on Classic and remember their engine apart from
negatives. Output stays in the scanner's RGB, so `color_source` is `Scanner` for every positive.

Left for phase 1: a saturation slider (the parameter exists), the Flat positive export preset for
slides (`develop::flat_positive` still skips positives), and a check on the owner's slide scans.
