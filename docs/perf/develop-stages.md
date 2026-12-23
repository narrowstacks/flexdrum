# Editing and a full Library (2026-12-23)

What a slider drag and a Library of hundreds of scans cost, what changed and what is left. Every
picture is the same, pixel for pixel, as before.

## Method

Release builds of main (#813) and of this change, 3 runs of each, alternating, in a cloud
container (4 cores, x86-64, software GPU) with no other load. The numbers are medians of the runs.

- UI: `just bench edit --scale 2` (`tools/bench/edit.txt`), 300 scans in the Library. The numbers
  are main-thread CPU per frame. The harness runs background work on the main thread, so
  `exposure-drag` also holds the draft's develop, which the app does on other threads.
- Develop: `cargo test --release -p flexdrum-imaging --test stage_bench -- --ignored --nocapture`,
  a synthetic 2400 x 1600 scan.

## Results

| UI, ms per frame | Median before | Median after | p95 before | p95 after |
| --- | --- | --- | --- | --- |
| library-scroll | 7.0 | 2.0 | 7.4 | 2.4 |
| library-hover | 0.09 | 0.04 | 10.3 | 2.6 |
| exposure-drag (with the develop) | 35.8 | 19.0 | 38.5 | 21.0 |
| develop-scroll | 3.1 | 2.7 | 5.6 | 5.0 |

| Develop, ms | Before | After |
| --- | --- | --- |
| Print, color negative | 31.1 | 15.6 |
| Print with a curve | 33.0 | 18.2 |
| Print, sharpened | 129.5 | 78.7 |
| Print, straightened | 97.2 | 82.0 |
| Print, slide | 39.7 | 18.2 |
| FlexColor engine | 19.1 | 18.5 |
| To the screen (Little CMS) | 30.1 | 30.8 |

## Changed

- The Library grid (up to 500 cells) and the Library part of the filmstrip (up to 200) build a cell
  only when it shows (`widgets::lazy_cell`). The layout still holds a box for each, so wrapping and
  scrolling are as before. A cell must say its height: `stacked_height` snaps each part to the
  screen's pixels as GPUI does, and debug builds check the result.
- The Print and Flat matrix path, the slide engine and the modern sharpener work on blocks of 256
  pixels, one channel and one step at a time (`helpers::{look_up, interpolate}`), so the compiler
  makes SIMD of the arithmetic between the table lookups. Tests compare them with each pixel
  worked out on its own.
- `helpers::round14` replaces `f32::round` in the pixel loops, a library call on x86-64.
- Modern sharpening makes its luminance plane on every core, and its blur runs row by row.
- Straightening skips the edge clamps for pixels away from the edges.
- The navigator's picture (`render::box_thumbnail`) is made on every core.
- The FlexColor engine keeps its fixed negative curves instead of computing them per render.

## Tried and left out

The FlexColor sharpener with its blurs run over whole lines: no gain for the unsharp mask, whose
time is in its per-pixel tables, and about 17% with the color noise filter (an earlier, noisier
run). Not worth a second form of code that must match FlexColor bit for bit.

## Left

The step to the screen is now the largest part of a Print draft. It is Little CMS's 16-bit
tetrahedral lookup; a replacement would have to give the same values.
