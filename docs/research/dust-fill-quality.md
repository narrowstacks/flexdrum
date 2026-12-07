# Why repaired dust looked stretched or pixelated (#203)

Question: repaired dust and scratches can look unnatural, stretched or pixelated. What causes it,
and what fill fixes it?

Short answer: the fill, not the detection or the viewer. FlexColor's repair (ported exactly in
`repair.rs`) fills anything wider than a speck by straight-line interpolation along a row or a
column, chosen per pixel, with "grain" made of 8 pixels of one column repeated along the run.
On grainy film that gives blocky staircases and herringbone patterns inside blobs, streaks
along scratches, and a smear across any edge or texture. Flexdrum now has a second fill, the
**texture fill** (`repair/texture.rs`), which heals each defect from nearby clean film, grain
included. Auto uses it by default; FlexColor's fill stays selectable and FlexColor's detector
keeps FlexColor's fill, so FlexColor mode is unchanged bit for bit.

## Method

- **Synthetic ground truth** (`repair::texture::tests`): a film-like picture (gradient, a step
  edge, diagonal stripes, grain about 2 px across whose strength follows the density), with
  defects of known shape darkened and marked exactly: specks of radius 2 to 6 on flat ground,
  stripes and an edge, a scratch across the edge, a diagonal hair, a vertical scratch, a 28 px
  blob. Each is filled both ways and compared with the hidden original on:
  - **error**: RMS difference of the 5 x 5 means (the picture under the grain), 14-bit levels. A
    fill cannot know the grain it replaces, so a fill with grain has a pixel error of about
    grain x 1.4 however right it looks; the 5 x 5 mean keeps the picture and most of the grain
    out of that.
  - **grain**: high-pass deviation (pixel minus its 3 x 3 mean) inside, over the original's,
    on pixels whose 3 x 3 neighborhood is all filled (the seam left out).
  - **streak**: high-pass correlation between neighbors along x or along y, inside.
- **Private scans** (4 Flextight 3F color frames, 3 TIFFs and one large TIFF; 15 to 63 Mpx,
  3200 dpi), through `tests/dust_fill.rs` (`real_scans`, ignored). Auto at level 50 marks; both
  fills run on the same marks. Numbers are per group of marked pixels of 40 px or more: grain
  inside against the clean film 2 to 4 px around, and the same streak measure. Crops for the
  contact sheets are developed with each scan's own setting through the viewer's tile path,
  so they are what 100 % shows. Crops of the private scans stay outside the repo.
- **Timing and memory** (`simulated_scans`, ignored): 80 and 160 Mpx simulated grainy scans
  with 0.02, 0.1 and 1 % marked (specks of 3 to 7 px with Auto's ring, 5 % of them hairs and
  scratches 3 px wide and up to 400 px long), heap peak counted by a test allocator.

## Root causes

1. **Per-pixel choice of direction** (pass 2 of `Repair`). Each marked pixel without two clean
   4-neighbors is interpolated along the shorter of its horizontal and vertical runs. Inside a
   blob the shorter run flips between rows and columns from pixel to pixel, so neighbors come
   from different pairs of end points: staircases and blocks, the "pixelated" look. Synthetic
   28 px blob on stripes: error 609 (texture fill 72); every blob and large speck on the
   contact sheets shows the blocks at 400 %.
2. **Repeated grain.** The grain added along a run is 8 samples of the column above the run's
   start (`GetRGBTexture`), indexed `step % 8`: along a horizontal run, the column's vertical
   grain is laid sideways and repeats every 8 px, and the next row's run takes the same column
   one row lower, so the pattern shifts by one per row. That is the herringbone or diagonal
   texture visible in the larger FlexColor fills on every sheet.
3. **Ramps between single grainy pixels.** Each run is a straight ramp between its two clean end
   pixels, so their grain is stretched across the gap: a streak per run. On the synthetic
   vertical scratch (3 px wide) FlexColor's fill has 0.61 of the film's grain and a neighbor
   correlation of 0.57 against the film's 0.26: a smooth band with grain streaked across it.
4. **No structure.** Interpolation along a row or column knows nothing of edges or texture: a
   speck on an edge or on stripes is filled with a smeared ramp (synthetic error 314 and 420,
   against 34 and 53).
5. **Speck pass**: a pixel with two clean 4-neighbors gets the mean of the two brightest. On
   1 to 2 px specks that is fine (and unchanged), but it is smooth and biased toward the
   brighter neighbors.
6. **Scratch shoulders** (both fills): Auto rings each speck with a pixel for its soft edge but
   not scratches, so the shoulders of a scratch stay and draw two faint lines along the repair.
   The texture fill widens scratch marks by a pixel (the patch writes those pixels too; the mask
   shown is unchanged).

Checked and not causes:

- **Resolution of the repair.** Exports, the banded export and the viewer's tiles all apply one
  full-resolution whole-scan patch (`Patch::find`, #107); nothing is filled at a lower
  resolution and then scaled up, and the tile tests prove tiles and bands equal the whole
  render. The viewer switches to tiles as soon as the screen shows more pixels than its working
  copy (`tiles::wants_tiles`), so the copy is never magnified (only the half-size draft during a
  slider drag is, for the drag).
- **The viewer at fit.** At fit the viewer runs detection and fill on its 2400 px working copy at
  the copy's dpi (as FlexColor's preview did): Auto marks 0.08 to 0.23 % there against 0.01 to
  0.07 % at full resolution, so the fit view is a different repair from the export. Its fill
  pixels are a few screen pixels, so it does not cause the stretched look, which needs 100 %
  or closer (tiles, full resolution). It is a separate follow-up (the fit view could show the
  full-resolution patch downscaled).
- **Banding or tile seams**: none; the patch is found once on the whole scan.

## The texture fill

For each group of 8-connected marked pixels (cut across its main axis into pieces of about 32
px when longer, overlapping 4 px each way and blended across the overlap):

1. **Search**: offsets around the piece, a coarse grid out to 3 x its size (at least 12 px) on
   half the ring, then every offset around the best on all of it. A source must be clean, in
   the scan, and not overlap the piece or its ring (so the grain right beside the defect is not
   repeated). The score is the squared difference of a 3 px ring of clean pixels around the
   piece and around the source, on the square root of the linear data (so shadows weigh like
   highlights), times a mild distance penalty.
2. **Heal**: the piece gets the source's pixels plus a correction that is harmonic inside the
   piece (a membrane, solved by over-relaxation in a fixed order) and equals, at the piece's
   edge, the ring's difference to the source's ring averaged over the clean pixels touching
   the piece within 2 px. Low-frequency light and color come from the surroundings; grain and
   structure come from real film at about the same density.
3. A piece with no clean source (in a crowd of marks) is filled last from its clean or filled
   neighbors, in rounds.

It reads only unmarked pixels, so pieces are independent: they run on every core, and the result
does not depend on the order or the number of cores. There is no randomness and no
trigonometry (whose last bits can differ between platforms). It writes a `repair::Patch`, so
banded export and tiles share one whole-scan patch as before.

## Results

Synthetic (240 x 200, `texture_fill_restores_grain_and_structure`):

| Defect | px | FlexColor error | Texture error | FlexColor grain | Texture grain | Streak FC / texture / original |
|---|---|---|---|---|---|---|
| speck r2, flat | 21 | 15.7 | 27.7 | - | - | 0.62 / 0.70 / 0.67 |
| speck r6, flat | 137 | 28.2 | 50.9 | 1.31 | 1.08 | 0.26 / 0.22 / 0.23 |
| speck r6, stripes | 137 | 420.2 | 53.0 | 1.14 | 0.91 | 0.37 / 0.39 / 0.54 |
| speck r4, on the edge | 69 | 314.3 | 34.4 | 0.15 | 0.95 | 0.58 / 0.89 / 0.91 |
| scratch across the edge | 297 | 37.0 | 31.2 | 0.98 | 1.03 | 0.81 / 0.85 / 0.81 |
| hair, diagonal | 407 | 47.1 | 22.7 | - | - | - |
| vertical scratch, 3 px | 489 | 19.5 | 27.4 | 0.61 | 0.96 | 0.57 / 0.21 / 0.26 |
| blob r14 on stripes | 665 | 608.8 | 72.1 | 1.63 | 1.02 | 0.48 / 0.34 / 0.35 |

On flat ground the texture fill's error is the grain it copies (FlexColor's smooth fill scores
lower there because it has none); wherever there is structure it is 5 to 9 times closer. Its
grain is within 10 % of the film's on every defect with an inside (the advanced-dust-removal
criterion asks 15 % on a 32 px defect).

Private scans, Auto at level 50 (groups of 40 px or more; the scans' numbers only):

| Scan | Size | Marked | Groups | Grain inside / around, FC | Texture | Streak FC / texture / film |
|---|---|---|---|---|---|---|
| 3F frame 1 | 15 Mpx | 0.068 % | 24 | 1.03 | 0.93 | 0.34 / 0.54 / 0.50 |
| 3F frame 2 | 15 Mpx | 0.036 % | 35 | 0.82 | 0.91 | 0.26 / 0.37 / 0.38 |
| 3F frame 3 | 15 Mpx | 0.043 % | 39 | 0.87 | 0.95 | 0.34 / 0.33 / 0.29 |
| 3F frame 4 | 15 Mpx | 0.020 % | 25 | 0.83 | 0.97 | 0.33 / 0.25 / 0.21 |
| TIFF 1 | 39 Mpx | 0.060 % | 111 | 0.91 | 0.94 | 0.29 / 0.25 / 0.25 |
| TIFF 2 | 40 Mpx | 0.011 % | 29 | 0.90 | 1.02 | 0.34 / 0.23 / 0.25 |
| TIFF 3 | 40 Mpx | 0.018 % | 62 | 1.04 | 0.83 | 0.42 / 0.38 / 0.47 |
| TIFF 4 | 63 Mpx | 0.038 % | 112 | 0.93 | 0.96 | 0.34 / 0.23 / 0.18 |

Medians over groups hide what the eye sees: FlexColor's fill keeps roughly the right amount of
high-pass energy (its repeated grain adds it back) but arranges it in blocks and a periodic
pattern, and the texture fill's streak follows the film around it (FlexColor's does not on the
frames where the film's own correlation is high or low). The contact sheets show it directly:
FlexColor's blobs carry visible block and herringbone patterns at 400 %, and edges and
textures across a repair are smeared; the texture fill's repairs show none of that, and on
picture detail Auto marked by mistake (a sign, a reflection) it copies a similar detail from
nearby rather than a smear.

Time and memory of the fill alone (`simulated_scans`; release build on a 10-core Apple Silicon Mac
shared with other builds, load average 13 to 22, so times are pessimistic):

| Scan | Marked | FlexColor | Texture | Texture heap peak |
|---|---|---|---|---|
| 80 Mpx | 0.02 % | 0.00 s | 0.06 s | 11 MB |
| 80 Mpx | 0.1 % | 0.01 s | 0.31 s | 15 MB |
| 80 Mpx | 1 % | 0.06 s | 3.7 s | 63 MB |
| 160 Mpx | 0.02 % | 0.01 s | 0.12 s | 22 MB |
| 160 Mpx | 0.1 % | 0.01 s | 0.61 s | 30 MB |
| 160 Mpx | 1 % | 0.13 s | 7.8 s | 125 MB |

The heap peak is what the fill holds besides the scan and the marks (the patch itself
included): 3 to 13 % of a 160 Mpx scan's 960 MB, inside the export budget of #173 and #185
(Auto's export may add 60 % of the scan). On the real scans the texture fill took 0.05 s at most,
next to Auto's 0.7 to 1.9 s of detection.

## Decisions

- Auto defaults to the texture fill; FlexColor's detector defaults to FlexColor's fill, so a
  FlexColor-mode repair is unchanged (golden hash `0xe35d_7a1a_6cc6_e7da`, and Auto's mask
  with FlexColor's fill keeps `0xefb5_d094_13f4_7272`). Either fill can be chosen in the Dust
  section; the choice is stored only when made (`FlexdrumDustFill`, dropped from the FlexColor
  flavor), so the default follows the detector.
- One healing step per piece rather than a full PatchMatch field over every pixel: defects are
  small and thin, a single offset per piece keeps grain coherent inside it, the overlap blend
  hides the joins of long defects, and it costs a fraction of a second at typical dust levels.
- Matching on the square root of the linear data: grain is roughly shot-noise-like, so its
  spread grows with the signal; the square root makes ring differences comparable in shadows
  and highlights.
- Scratches are widened by one pixel in the texture fill only: the shown mask and FlexColor's
  fill stay as they were.

## Follow-ups

- The fit view repairs its working copy at the copy's dpi and so differs from the export (see
  above); it could show the full-resolution patch downscaled once the patch exists.
- Auto sometimes marks picture detail (a sign, a bright reflection) or a region larger than the
  defect next to it; that is detection (#127, #141), not the fill.
