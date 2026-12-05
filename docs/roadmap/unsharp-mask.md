# Unsharp mask and color noise filter (FlexColor port)

Status: planned | Size: M | Group: Image processing and color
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
