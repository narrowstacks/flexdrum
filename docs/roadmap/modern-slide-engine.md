# Modern slide engine

Status: done-partly (left: a check on real slides, a second longer exposure) | Size: L | Group: Image processing and color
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
   chromaticity in any linear space, and no channel can clip. A path to white takes the
   color out of tones near neutral (the warm whites of real slides too) in the last tenth below
   white. Strong colors keep theirs:
   a bright yellow has red at the top long before blue gets there (#838).
5. Encode as the classic engine does (gamma 2.0, scanner RGB). The output is described by the
   scanner input profile (`icc::Source::Scanner`), so FlexColor's, a named, or a per-unit IT8
   profile converts it downstream with no new plumbing.

Flat output: no contrast, shoulder or toe; the white is raised until at most 0.01 % of samples
clip. For grading elsewhere, like the negatives' Flat positive.

## Phases

1. Core engine (this PR): `SlideParams`, render, auto fit (exposure and white balance from
   scene statistics: a highlight white patch blended with a midtone log gray-world estimate,
   capped), Print and Flat for positives, auto corrections, neutral picker, flexctl.
2. Faded-dye restoration: per-channel gamma in log space fitted so the faded channels' shadow
   depth matches the deepest one, above one black for all channels. A strength slider that refits.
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

Phase 2: `slide::Fade` (stored as `Fade` in the slide params: `Restore`, `Gamma`, `Pivot`). A
dye that fades loses a share of its density, so its channel becomes a power of what it was about
its white; the fit reads each channel's density at its 2nd percentile above a flare estimate
(half the lowest channel black) and gives each channel the power that makes its shadows as deep
as the deepest channel's (capped at 2.5). Restoring moves the black to one level for all
channels (a faded dye's lifted Dmax is not black) and refits the white balance on the restored
pixels; the fit runs always, the restoration is the user's choice (`develop::restore_fade`, the
Conversion section's "Restore faded dyes" strength slider, 0 to 100 %, with a note naming the
faded dye, the knob `FadeRestore` refitting on change as Auto % does; `flexctl --restore-fade`). Auto and a change of engine keep it. On a synthetic slide whose cyan dye kept
60 % and yellow 80 % of their density, the restored Print render matches the unfaded one closely;
scene color moves the fit by up to about 0.2 (a warm sunset reads as a slightly faded slide), so
it is not automatic. Left: a check on real faded slides.

Phase 3: `slide::Recovery` (stored as `Recovery` in the slide params: `Amount`, `Noise`), for Print.
The fit measures each channel's noise from how much neighbors differ in the darkest tenth of the
picture, at the fit's own size of 1024 pixels: the noise that shows with the whole picture in view.
Single pixels of a large scan have more, and at 100 % some of it is lifted. The scanner's stored dark
standard deviation is not used, because its unit is not certain. The curve lifts the norm between
three times that noise over the darkest level and 0.1 of white, most halfway between them in stops, by a fifth of the
distance and at most 2 stops, so a noisy scan gets less and the curve always rises. Near the noise
the color fades to gray, because there the channels differ by chance. The amount is the user's
choice ("Dark detail" in Adjust, 0 to 100 %; `flexctl --dark-detail`), 0 by default; Auto
measures the noise again and keeps it. Checked on simulated slides only.

The saturation slider came with the white balance sliders (#680), and the Flat positive export
covers slides ([flat-positive-output](flat-positive-output.md)).

Left: a check of the fit, the restoration and the recovery on the owner's slide scans, which should
also settle whether the black (80 % of the darkest 0.1 %) is a good flare estimate for pictures
with no dense areas; and blending a second, longer exposure once
[multi-pass-and-oversampling](multi-pass-and-oversampling.md) has one.
