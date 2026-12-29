# Grain-limited dpi finder

Status: done-partly (test strip scan, result per stock and a check on hardware pending) | Size: M | Group: Scanning and hardware
Depends on: hardware-bring-up-848, autofocus (a defocused test strip reads as "no detail"),
roll-cataloging-and-metadata (stock presets)

Implemented, on a finished scan (no test strip yet):

- Measurement (`crates/flexdrum-imaging/src/resolve.rs`): power spectra of 256 px tiles of the green
  channel, in density, with dust left out. Each detailed tile is compared with the plainest tiles of
  the same density; its detail ends where its power falls to 0.35 of the noise. Tiles whose detail stops
  falling with frequency have stronger grain than the plain ones, and do not count. The answer is the
  90th percentile of the tiles, times 1.25, rounded up to 50 dpi. It refuses scans with no plain
  area, no fine detail or too few pixels.
- Focus: not checked. A warning from how early the grain fades was tried and dropped, because it
  also came up on a crisp scan.
- `flexctl resolve` and Info > Best resolution show it, with the detail over the grain as a chart.
- Checked on synthetic film (a known cutoff is found within 10 %) and on 20 real 848 scans at
  3200 dpi, by eye on crops resized to the answer and back. Not checked at 6300 or 8000 dpi.

## Goal

Tell the user the lowest dpi that still holds all the detail on a given film, from a short test
strip scanned at the highest dpi the holder allows, and remember the answer per film stock. Most
films stop gaining real detail long before 8000 dpi; past that point the extra pixels only resolve
grain, and scans get slower and four to sixteen times larger.

## Background

- Horizontal resolution comes from optics, vertical from drum steps; take 1 is the only mode that
  uses every sensor pixel, and the 848's range is 950 to 8000 dpi
  (`docs/resolution-and-improvements.md`, confirmed from `_kModelProperties`).
- Crop-aware optical zoom already gives an honest optical dpi per crop
  (`crop-aware-optical-zoom.md`); this item picks which dpi to ask for.
- The stock database (`crates/flexdrum-imaging/src/stocks.rs`, `Stock`) has name, maker, type, ISO,
  process, formats and a Print contrast; nothing about resolution yet.
- Autofocus is planned but not built (`autofocus.md`); a soft strip would make any film look
  "grain limited" at a low dpi, so the measurement must refuse or warn when focus is unknown.

## Implementation ideas

- "Find best dpi" action on a crop: scan a strip about 3 mm tall across the crop at the highest dpi
  the current zoom allows (take 1), on the area with the most texture in the preview (same picker
  as autofocus's crop focus line).
- `crates/flexdrum-imaging/src/resolve.rs`: on green (or luma) in linear light, take the radially
  averaged power spectrum of several 512 px tiles, subtract the noise floor measured on a flat area
  or from the dark std dev in provenance, and find the spatial frequency where image signal meets
  the noise floor. Convert that cutoff to dpi with a margin (for example 1.25x Nyquist).
- Report three numbers: "all detail" (cutoff dpi), "grain visible as texture" (where grain itself
  is resolved), and the current dpi; show the spectrum in a popover like autofocus's score curve.
- Save the result on the roll and optionally on the stock (`Stock.max_useful_dpi` in the user's
  `stocks.toml`), and suggest it in the scan panel for later frames of that stock.
- `flexctl resolve <file.3f>` runs the same analysis on an existing high-dpi scan.

## Open questions and risks

- Grain and image detail overlap in frequency; the method finds where the spectrum flattens into
  noise, which is a useful practical limit, not a physical truth. Wording in the UI must say so.
- Camera shake, lens softness and subject blur limit detail too. That is fine: the number answers
  "how much of this frame is worth scanning", which is what the user wants.
- Scanner flare and the lens MTF of the 848 at each zoom are unknown; measure on a resolution target
  first so the analysis does not blame the film for the scanner's limit.

## How to test

- Unit: synthetic images blurred to a known cutoff plus white noise; recovered cutoff within 10 %.
- Simulator: a test chart rendered with a configurable blur; the finder returns the configured dpi.
- Hardware: Velvia 50, Portra 400 and HP5 strips at 8000 dpi (24x36 HiRes); compare the suggested
  dpi against a blind side-by-side of downsampled scans.

## Acceptance criteria

- On the hardware test set, a scan at the suggested dpi is indistinguishable from the 8000 dpi scan
  downsampled to the same size in a blind comparison, and the suggestion is saved per stock.
