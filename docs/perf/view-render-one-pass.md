# One Little CMS pass per view render (2026-12-07, issue #19 part 1)

## What changed

A view render used to convert the developed picture twice: to the output space with the export's
`Conversion` (kept whole for the histogram and the clipping map), then from that to the display
with `DisplayTransform`. Now:

- The picture goes to the display through `icc::ViewTransform`: one Little CMS transform from the
  source profile through the output space to the display. The export's leg goes in as a device
  link made from the export's own transform (so its intent, perceptual for the 848, is kept);
  Little CMS chains it with the output profile and the display profile (relative colorimetric
  with BPC, as before) into one 65-point lookup table. Gray joins the two lookup tables exactly.
  Output spaces equal to the display, and unconverted exports, keep the old path (one pass
  already).
- The histogram counts a subsample (every 4th pixel each way) converted to the output space.
  Crop histograms read the same subsample.
- The clipping map is lazy (`render::LazyClipMap`): it keeps the developed pixels and converts
  them all only when a clipping overlay is first asked for. Tiles make their clip map only when
  an overlay is on, and develop again for it when one is switched on later.

Exports are untouched: `Conversion::apply` is the same code and the export path never uses
`ViewTransform`.

## Viewer pixels: not bit-identical, closer to the export

The joined transform skips the export's rounding to 14 bits between the two legs and
approximates the whole path with one table, so it is not the old viewer's result bit for bit.
The old viewer was not exact either: the 16-bit `DisplayTransform` is itself a lookup table, and
in saturated shadows it strayed far from an exact conversion of the export.

Both measured against `icc::exact_display_rgb`, the 16-bit export converted to the display by
Little CMS in floating point (no table), worst channel in 8-bit levels and share of pixels more
than one level off:

| Case | Old two passes | Joined |
| --- | --- | --- |
| Matrix profiles (approximate scanner profile, or sRGB source), grid of the RGB cube plus a fine shadow grid, every output space, sRGB and P3 displays | up to 28 levels | at most 1 level |
| 848 profile, same grid | 12 to 26 levels, 1.4K to 18.7K points past 1 | 9 to 13 levels, 0.7K to 2.4K points past 1 |
| Real color negative (848 3F), Adobe RGB, sRGB display | 12 levels, 2.4% past 1 | 6 levels, 1.7% past 1 |
| Same, ProPhoto, sRGB display | 17 levels, 21.6% past 1 | 6 levels, 1.2% past 1 |
| Photoshop-resaved color 3F, Adobe RGB, sRGB display | 16 levels, 7.8% past 1 | 10 levels, 2.4% past 1 |
| B&W 848 3F (gray) | 1 level | 1 level (same pixels) |

Joined vs old viewer on the real negative (Adobe RGB, sRGB display): up to 7 levels apart, 1.0%
of pixels more than one level apart. The large differences sit at the scanner gamut's edge (a
channel near 0, another high), where both are approximations.

Table size: at Little CMS's default 49 points the real negative was 8 levels and 3.4% past 1
(worse than the old path); 65 points gives the numbers above and builds in about 0.1 s once per
(input profile, source, output space, display); 97 points would give 4 levels and 0.4% but takes
0.3 s to build. Per-pixel cost is the same at all three sizes.

Tests: `icc::tests::joined_view_transforms_show_the_export` (matrix profiles within 1 level; the
848, when `vendor/` has it, never worse than the two passes), and
`render::tests::viewer_pixels_are_the_export_converted_to_the_display` (joined cases within 1
level of the exact conversion of the TIFF export read back, others exactly the display transform
of it).

## Histogram subsample

Share of pixels per bin within 0.13% of the full picture's, and at the clipped ends within 0.08%,
on three real scans (the clipping warning fires at 0.5%).
`render::tests::the_histogram_sample_follows_the_whole_picture` holds it to 0.2% and 0.1%.

## Timing

Apple M4, release build, `render::tests::view_render_time` and `tiles::tests::tile_batch_time`
(ignored tests; median and fastest of 15 runs). Other agents were building on the machine, so
medians swing; the before and after test binaries were run alternately, 3 rounds each with the
approximate and the real 848 profile. Ranges are of the fastest run per round, then of medians
from a quieter sequential run.

| 2400 x 1600 view | Before | After |
| --- | --- | --- |
| Adobe RGB, P3 display (fastest) | 29.7 to 38.0 ms | 14.6 to 22.5 ms |
| Adobe RGB, P3 display (median, quiet run) | 31.8 to 45.2 ms | 17.0 to 26.2 ms |
| Adobe RGB, sRGB display (fastest) | 29.5 to 47.3 ms | 15.3 to 24.6 ms |
| Display unmanaged (fastest) | 23.4 to 43.5 ms | 7.6 to 13.5 ms |
| P3 display, clipping overlays on (fastest) | 33.5 to 47.4 ms | 28.9 to 40.8 ms |

| 8 tiles of 512 px (one tile job) | Before | After |
| --- | --- | --- |
| No overlays (fastest) | 12.2 to 14.6 ms | 7.1 to 9.8 ms |
| Clipping overlays on (fastest) | 12.5 to 14.0 ms | 12.4 to 14.9 ms |

The saving is larger than the 8 ms the issue estimated: besides the conversion pass, a render no
longer builds the clip map or counts the histogram over every pixel (both serial). With the
clipping overlays on, both conversions still run, so that case is about as before.
