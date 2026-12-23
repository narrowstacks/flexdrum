# Unsharp mask and color noise filter (FlexColor port)

Status: done (FlexColor port, classic UI, modern sharpener) | Size: M | Group: Image processing and color
Depends on: nothing for the port; preview-cache for interactive speed

## Goal

Port FlexColor's `CSharpenAndBlur` exactly for the classic engine (so classic renders match
FlexColor's output, which they currently miss partly because USM is absent), then offer a cleaner
modern sharpener for the modern engines.

## Background

`docs/re/image-pipeline.md` Part II §II.1 and §II.2 (all confirmed unless noted):

- Runs after the tone LUTs, color correction and lightness, before ICC conversion.
- Luma-only USM: `Y = (299R + 587G + 114B)/1000`, Gaussian blur with `w(x) = exp(-(x/sigma)^2)`,
  integer taps for x = -4..4 kept when above 1000/10000, separable, edges replicated.
- `sigma1 = USMRadius * s / 10` (s = output scale, floored for previews), tone-dependent amount
  table (two-piece quadratic around the dark limit), noise threshold table from `USMNoiseLimit`,
  same delta added to R, G, B.
- Dark limit is never below "shadow point plus scanner noise" (`FinalNoiseLimit`).
- Color noise filter: blur chromaticity (r, b in a gamma-2 linearised space) with sigma2 while
  keeping intensity; skipped in small previews (s <= 0.8).
- Quirks: live scans add 120 to USMAmount, 3F reprocessing does not (`Reset` step 5); tone table is
  mirrored for color negatives; `USMColFactor` affects only the USM preview pane, never the
  output (`CSharpenYcc`); negative amounts are ignored when the color noise filter is on.
- Validation gap: `docs/re/3f-format.md` §14 attributes the residual 0.87-level mismatch on a real
  3F to ColorSync and USM.
- `crates/flexdrum-imaging/src/pipeline.rs` header lists USM as not yet ported.

## Implementation ideas

- `crates/flexdrum-imaging/src/sharpen.rs`: `ClassicSharpen::new(correction, noise, scale,
  source: Live|File)` builds kernels and tables once; `apply(&mut Image)` runs in 14-bit integers
  with the same integer divisions. Process in row bands with `h` overlap so it parallelises
  (rayon) and streams.
- Decide the +120 quirk: replicate it only when rendering a document whose settings came from a
  live FlexColor session (inferred rarely relevant); default to "as stored" and show the effective
  amount in the UI.
- Modern sharpener for the modern engines: luminance USM in linear light with radius in microns
  on film (so the same setting looks the same at any dpi), plus an optional grain-aware threshold
  using the dark std dev.
- UI: Sharpen section with Amount, Radius, Threshold, Dark limit; preview at 100 % zoom area
  (`zoom-and-pan.md`), because sharpening is invisible in a fit-to-window view.

## Open questions and risks

- UI slider ranges were not decoded (PPob resources); use the shipped preset values as anchors.
- Auto-USM trigger (`CImageData+0x68`) is unresolved; leave auto-USM out until understood.

## How to test

- Unit: kernel taps for radius 10 and 25 against the values in §II.2.3; amount and noise tables at
  sample points; a step edge sharpened by known overshoot.
- Golden: real 3F IFD2 rendered with its own setting must match IFD1 closer than today (target
  mean error under 0.5 levels once ICC is also ported; see `golden-reference-tests.md`).
- Performance: full-resolution 6x6 (7992 x 7992) sharpen under 1 s on an M-series Mac (target).

## Acceptance criteria

- Classic output with USM on matches FlexColor's own output on the owner's real files within the
  golden test tolerance.
- Previews and exports use the same code path; only the scale differs.

## Status

Done (2026-12-05), the FlexColor port: `crates/flexdrum-imaging/src/sharpen.rs`.

- `Params::new` ports `Reset` (scale floor, sigma1/sigma2, ApplyUSM off, dark limit floored by
  `FinalNoiseLimit`, noise limit, mirrored table for color negatives). `Kernels`, `amount_table`
  and `noise_table` port `CalcMatrix`, `CalcAmountTab` and `CalcNoiseTab` with FlexColor's float
  and integer precision; `ClassicSharpen::apply` runs the scalar `HorizontalSum`/`VerticalSum`,
  `Sharpen` and `Factor` on whole images with the same edge replication, plus the color noise
  filter (`RGBToYrbY`/`YrbYToRGB`).
- The classic engine sharpens after lightness and converts gray Modes after the filters, as
  FlexColor's line handlers do. `develop` uses scale 1 (exports, and the 3F corrected preview,
  which FlexColor also sharpens at scale 1); the app's view uses `develop_scaled` with the view's
  size over the scan.
- The +120 quirk: Flexdrum always renders as FlexColor reprocessing a file (`Source::File`, no
  +120); `Source::Live` exists for a future live-scan path.
- Golden test on the owner's 848 file (USMAmount -60, radius 10): mean 0.87/0.87/0.85, p99 9,
  max 40 before; 0.02/0.03/0.04, p99 1, max 1 after. The 3F's corrected preview is not ICC
  converted (docs/re/3f-format.md §5.2), so USM was the whole residual. The golden threshold is
  now mean 0.1.
- Speed: 7992 x 7992 USM in about 0.5 s single-threaded (debug build, imaging at opt-level 3);
  with the color noise filter about 2 s.

UI (2026-12-05): a collapsed "Sharpening" section above Info in the right panel, classic engine
only (the Print and Flat engines show a note that they have no sharpener yet). It has the USM
toggle (`ApplyUSM`), Amount (`USMAmount`, -100 to 500 %), Radius (`USMRadius`, 0.1 to 5.0 px),
Threshold (`USMNoiseLimit`, 0 to 255), the color noise filter toggle (`ApplyCNFilter`) and its
strength (`ColorNoiseRadius`, 0.0 to 5.0 px). The values are `develop::Sharpening` inside
`Adjustments::Classic`, so they are part of edit history (a drag is one undo step), copy/paste
adjustments and saves, in FlexColor's own keys. Viewer cost on a 2400 x 1800 view (debug build,
imaging at opt-level 3): 11 ms without USM, 42 ms with it; the color noise filter adds nothing in
the view (skipped at scale 0.8 and below) and costs 128 ms at scale 1.

Modern sharpener (2026-12-08, #207): `crates/flexdrum-imaging/src/sharpen/modern.rs`, for the
Print and Flat engines only, so the classic engine (FlexColor mode) renders exactly as before.

- Luminance unsharp mask in linear light: the engine's sRGB output is decoded, Rec. 709
  luminance is blurred with an exact-tap Gaussian (`helpers::gaussian_blur_exact`, band-exact so
  tiles and banded exports match the whole render), and the change in luminance scales the three
  channels (hue kept) above a small floor.
- Radius in microns on the film: sigma in pixels is `microns x dpi x scale / 25400`, so one
  setting looks the same at any scan resolution and the fit-to-window view shows what the film
  shows at that size. An unknown resolution reads as 3200 dpi.
- Grain limit: a share of local brightness (percent contrast, not levels). Detail under it is
  cored smoothly (half strength at the limit, 0.94 at twice it), so grain is left alone in
  highlights and shadows alike while edges sharpen. This replaces the planned threshold from the
  dark std dev: that measures the CCD's noise in the densest parts of the film, which the
  negative engines turn into the positive's highlights, while grain spreads over every tone.
- Settings: `FlexdrumSharpen` (Amount 0 to 300 %, Radius 2 to 40 microns, Grain limit 0 to 20 %),
  absent when at the defaults (off). Pasted with the Sharpening group, so it goes through copy
  and paste and full setups; FlexColor saves drop it like every `Flexdrum*` key.
- One engine call for a setting: `develop::render_engine` wraps the engine with the sharpener
  for develop, banded exports and viewer tiles; `look_engine` (LUTs, per-pixel) leaves it out.
- UI: the Sharpening section shows Amount, Radius and Grain limit for Print and Flat.
- Speed: 7992 x 7992 in 0.7 s (sigma 1 or 2.5 px, imaging at opt-level 3, all cores).

## Modern noise reduction (Print and Flat)

`crates/flexdrum-imaging/src/noise.rs`, stored under `FlexdrumNoise`, runs after the engine and
before the modern sharpener.

- The encoded picture is split into luminance and two color differences, and each into up to five
  bands of detail (undecimated B3 spline wavelets). Per pixel, detail with local energy E keeps
  E² / (E² + T⁴) of itself: noise fades, detail stays, with no hard step. The two color
  differences share one energy.
- T falls with the size of the band (grain averages out over area). On three of Aaron's scans at
  3200 dpi, the grain's deviation fell by about 0.56 per band, and 70% took out most of it.
- Sizes are in microns on the film. In a fit view the pixels are larger than the grain, so the
  filter is not built at all.
- Keep detail lowers the share that goes where the smoothed luminance slopes. Highlights /
  Shadows scales T with the tone.
- Nothing is measured from the whole picture, so bands and tiles match a whole render.
- FlexColor's color noise filter in a tool setup becomes the color half, at twice its radius.

Follow-ups:

- Showing sharpening at 100 % zoom (`zoom-and-pan.md`): the section edits the view render, where
  the radius is scaled by the view size, so a fit-to-window view hides most of the effect.
- The color noise filter follows the scalar reference; FlexColor on Intel uses an SSE2 path with
  a float reciprocal for it, which may round differently by a level (docs/re/image-pipeline.md
  §II.1). No real file with the filter on has been compared yet.
- Auto-USM (`CalcAutoUSM`) is left out until its trigger is understood.
