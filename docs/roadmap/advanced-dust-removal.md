# Advanced dust removal without infrared

Status: done-partly (candidate scoring and frame edges, #127; scratches at any angle, #142; texture fill, #203; light scratches and cables, #181) | Size: L | Group: Image processing and color
Depends on: dust-and-scratch-removal (detectors, repair), #107 (whole-scan repair, `repair::Patch`),
#111 (editable dust masks with a brush); channel-registration only if the B&W validation needs it

Research: [../research/dust-removal-without-ir.md](../research/dust-removal-without-ir.md).
Builds on: [dust-and-scratch-removal.md](dust-and-scratch-removal.md).

## Goal

Find dust, lint, hair and scratches more reliably on color and B&W scans, with fewer false marks
on stars, specular highlights and fine picture detail, and repair larger defects without
smearing grain. Visible light only: Flextight scanners have no infrared channel, so Digital
ICE-style cleaning is not possible on them, and this item does not try.

## Background

- **No IR on Flextight.** The 848 delivers RGB only (`docs/re/scan-flow.md` §3.2, confirmed), a
  raw 3F is always 3 samples (`docs/re/3f-format.md` §4.1, confirmed), and Hasselblad lists the
  X1/X5 sensor as "CCD (3x8000)" with a lamp chosen for low infrared. The X5's "hardware" dust
  removal is a light condenser, not IR (research §1).
- **Today** (dust roadmap): FlexColor's detector and repair are ported exactly. Auto finds specks
  with a difference-of-Gaussians stack over grain noise, keeps those that are denser than every
  direction and about equally denser in each channel, and finds scratches with a ridge filter.
  Known gaps: false positives on dense picture detail, run fill smears texture on specks wider
  than about 8 px.
- **#107** repairs the whole scan once and patches bands (`repair::Patch::find` takes any mask).
  **#111** adds brush strokes (add or remove) stored as vectors in `FlexdrumDustEdits`, applied
  to every render.
- **Research findings** that drive this item:
  - In scan density, dust is always denser than its surroundings; so are stars and highlights on
    negatives. The useful extra cues without IR are edge sharpness (dust is imaged only through
    the scanner lens), a flat interior (opaque, no grain inside), opacity (reading at the
    dark-noise floor), and shape.
  - The best published learned film-damage detector reaches IoU 0.26 on real 4K scans, and its
    authors judge learned methods well below hand restoration. LaMa with a given mask was the
    best fill of eight. Diffusion fills are too slow and unreliable (Ivanova et al., CGF 2023).
  - Emulsion scratches on color negatives can be *less* dense and colored. Both detectors look
    only for denser defects.
  - B&W: the 848 always scans RGB, and B&W 3F files keep all three channels. No prior art uses
    this for dust. Pilot on seven of the owner's silver B&W 3F scans: four 35 mm frames at
    3222 dpi, three on infrared film at 3200 dpi; research §6.5, numbers only, no images.
    - Dust is slightly warmer than the silver (AUC 0.69 alone).
    - Adding the RGB cues to luminance cues raised AUC from 0.84 to 0.88. False positives at
      90 % recall fell from 103 to 81 of 247.
    - Channel shifts showed nothing (channels registered within 0.06 px).
    - Dust never reached the noise floor (D 0.8 to 2.1), so the opacity cue failed.
    - Auto at level 50 marked 0.1 to 1.3 % of these frames, mostly grain clumps, picture
      highlights and frame edges.

## Implementation ideas

Keep FlexColor's detector and repair unchanged (parity and golden tests). Everything below is in
Auto and the Flexdrum repair path.

1. **Candidate scoring for Auto.** Keep the DoG candidates (seed threshold lowered a little) and
   compute per component:
   - edge width per side, compared with the scanner's edge spread at this dpi (measured once from
     a sharp edge, e.g. the frame edge or holder);
   - interior variance over the grain variance expected at that density;
   - opacity: fraction of pixels at or below the dark-noise limit (a bounded reading, as the
     densitometer defines it). Useful only for large specks: in the B&W pilot no dust reached
     it;
   - neutrality (exists), with each channel weighted by its own noise;
   - shape: area, elongation, curvature, orientation relative to the transport direction;
   - on B&W, deviation of the excess density's R/G and B/G ratios from the frame's own silver
     color (the median over all candidates), in units of grain chroma noise.
   Drop candidates on the frame or film edge (frame detection knows where they are); they were
   15 of Auto's 168 strongest candidates in the B&W pilot.
   Combine them into a score (start with a hand-weighted logistic model); Level sets the score
   threshold. Store nothing new: the score is recomputed from the scan.
2. **Lighter colored scratches on color negatives:** a ridge detector of the opposite sign on
   each channel's density, kept when long and thin and unequal across channels.
3. **Learn from brush edits (#111).** A remove stroke over a detected candidate is a negative
   label, and an add stroke where no candidate was is a missed one (lowers the seed threshold
   locally). Fit the logistic weights per user (and optionally per film stock) from those labels;
   keep the shipped weights as the prior. Opt-in, local, explainable, a few kB.
4. **Grain-aware fill** for components wider than about 6 px: split into a smooth layer and a
   grain residual; fill the smooth layer by coherence transport (Bornemann and März) and the
   residual with grain patches sampled from a ring at matching density, seeded deterministically
   so banded export equals a whole render. It plugs into `repair::Patch` (#107): one fill per
   component, in parallel, cost proportional to masked area.
5. **Optional LaMa fill** for components above a size threshold (about 64 px), behind a setting:
   run on a crop around each component with Flexdrum's mask, locally (ONNX Runtime or Core ML;
   runtime choice open). Never for specks, never on the whole image.
6. **Performance:** measure Auto's full-resolution detection on a 100+ Mpx scan after #84; if it
   is the bottleneck, compute the coarse DoG scales on a downsampled pyramid.
7. **B&W RGB-cue validation (the pilot is done; this is the larger run):**
   - Data:
     - the owner's silver B&W 3F scans: the pilot's 35 mm frames at 3222 dpi and the
       infrared-film frames at 3200 dpi, plus new ones at 6000 dpi or more if possible (the
       chromatic cue may only show at high dpi);
     - a chromogenic B&W (XP2), and the owner's color negative as a control.
     Files stay on the owner's machine; the report gets numbers only. The simulator cannot
     validate this (it has no dust physics); it only tests the plumbing.
   - Labels: at least 150 dust, lint and hair candidates and 300 picture-detail candidates (stars,
     highlights, hair in the picture, grain clumps), marked with the #111 brush on full-size
     views rather than small crops. The pilot had 26 dust examples, labeled on crops.
   - Candidates: Auto's components, and also brush-added dust Auto missed, so recall is
     measured too.
   - Features per candidate:
     - chroma deviation of the excess density from the frame's silver color, in grain chroma
       noise units;
     - per-channel size and centroid shift (after checking registration, which was within
       0.06 px in the pilot);
     - the luminance cues of idea 1.
   - Tool: an ignored test or a `flexctl` subcommand that writes the features as CSV. The pilot
     used throwaway scripts outside the repo.
   - Measure: leave-one-frame-out AUC, and false positives at 90 % and 95 % recall, for
     luminance cues alone vs luminance plus RGB cues.
   - Decision: keep the RGB term only if it cuts false positives at 90 % recall by at least a
     fifth on the larger set, as in the pilot (103 to 81). Build no separate RGB detector for
     B&W either way, and record the result here.

## Open questions and risks

- Edge sharpness needs the scanner's edge spread per dpi and focus state; at low dpi (preview
  sizes) the cue disappears, so previews and full scans may mark differently. Accept, or apply the
  cue only above a dpi.
- Opacity works on negatives (picture Dmax is far from the noise floor) but not in deep slide
  shadows; the score must lean on other cues for positives.
- Training on one user's edits can overfit to one roll; keep the prior and cap the weights.
- LaMa: weight size (about 200 MB, unverified), training-data terms (unverified), runtime
  dependency weight, and the universal (arm64 + x86_64) build. Could ship as an optional
  download.
- B&W RGB cues are weak. The pilot's gain (a fifth fewer false positives) rests on 26 dust
  examples labeled by one reviewer on small crops, and may not hold. The
  chromatic-aberration cue showed nothing at 3200 dpi. It is untested at 6000 dpi and up.
- Why is dust on these B&W negatives slightly warmer than silver (organic dust, or the
  scanner's blue channel seeing the halo differently)? It matters for whether the cue
  carries over to other stocks and scanners.
- Does the 848 have a diffusing light condenser like the X5? It changes how visible dust and
  base scratches are. Check on hardware or with the owner.
- Is a two-mount rescan (dust moves, picture does not) worth offering for valuable frames? It
  needs sub-pixel registration between mountings; needs hardware.

## How to test

- Synthetic: FilmDamageSimulator (MIT) damage over Flexdrum's synthetic grain and over real
  crops, plus synthetic "stars" (lens-blur-shaped dense dots) and highlights; precision and
  recall per class, before and after scoring.
- Real: the owner's 3200 dpi color negative, and B&W 3F scans when available; marked fraction,
  and blind A/B crops against the current Auto and FlexColor repairs.
- Fill: error on smooth gradients and grain statistics (variance and power spectrum) inside
  repaired areas vs the surround, for 8, 16, 32 and 64 px defects.
- Exactness: banded export equals a whole render with the new fill (as in #107).
- Offscreen UI: the existing `tests/ui/dust.txt` and `dust-brush.txt` keep passing.

## Acceptance criteria

- On synthetic damage with stars and highlights, Auto with scoring keeps recall at or above
  today's (0.99) and cuts false positives on stars and highlights by at least half.
- On the owner's real negative, no visible dust left at 100 % in the crops used for the current
  numbers, and fewer marks on dense picture detail than Auto today.
- The grain-aware fill: grain variance inside a filled 32 px defect within 15 % of the
  surround, and no visible smear in a blind comparison against the run fill.
- A remove stroke on a false mark changes the classifier so that the same kind of detail is no
  longer marked on the next frame of that roll (with learning on).
- On the owner's silver B&W scans at level 50, Auto with scoring marks under 0.2 % of each
  frame (0.1 to 1.3 % today) while keeping every dust speck in the pilot's labeled set.
- Frame and film edges are never marked.
- The B&W validation's result is recorded in this file with its numbers: AUC with and without
  RGB cues, and false positives at 90 % recall. The RGB term ships only if it meets the rule in
  idea 7.
- FlexColor detector output and golden tests unchanged.

## Done (#127)

Idea 1, candidate scoring for Auto, without opacity (it failed in the pilot):

- `dust::measure` computes per candidate: contrast against the patches around it, texture of the
  ring around it, edge width (20 to 80 % contours) and edge over radius, roughness of the core,
  elongation, and on B&W the tint against the frame's silver. `dust::score` combines them in a
  hand-weighted logistic model; Level sets the least score.
- Candidates and scratch lines on a frame or film edge, outside the pictures frame detection
  finds, or at the scan's border are dropped.
- `dust::detect_report` and `dust::candidates` expose the counts and cues;
  `crates/flexdrum-imaging/tests/dust_bench.rs` (ignored) runs them on scans named by
  `FLEXDRUM_DUST_BENCH` and can write the cues as CSV for labeling.
- Synthetic fixture (`dust::tests::scoring_keeps_dust_and_drops_look_alikes`): 44 of 44 dust
  specks and fibers kept; stars 40 to 14 and specular dots 14 to 4 of the candidates today's
  tests let through (54 to 18, a cut of two thirds); no speck kept on grain alone.
- FlexColor's detector and repair hash unchanged; Auto's golden hash updated.

On the owner's scans (numbers only), share of pixels marked at level 50, before and after:

| Scan | Before | After | Candidates scored out | On an edge |
| --- | --- | --- | --- | --- |
| B&W 35 mm, 3222 dpi (4 frames) | 0.49 to 0.99 % | 0.015 to 0.043 % | 290 to 875 | 4 to 100 |
| B&W infrared film, 3200 dpi (3 frames) | 0.09 to 1.32 % | 0.011 to 0.059 % | 76 to 7322 | 11 to 387 |
| Color negative, 3200 dpi (control) | 0.064 % | 0.036 % | 130 | 120 |

Every B&W frame is under 0.2 %. Detection time is about the same on 35 mm frames and up to
about 0.6 s slower on the 7000 px wide frames (frame detection and the cues), best of 5.

## Done (#141)

Real specks just inside a frame edge are repaired again: specks are dropped only outside the
picture (see Decisions). Synthetic fixture
(`dust::tests::dust_inside_a_frame_edge_is_kept`): 12 of 12 specks 40 to 54 px inside a frame
edge kept (0 of 12 with the old band), 12 of 12 in the rebate dropped, and 16 texture candidates
within 0.5 mm of the edge scored, none kept. Golden hashes unchanged.

On the owner's scans at level 50 (numbers only), frame-edge drops, kept specks and share marked,
before and after:

| Frame | On an edge | Kept | Marked |
| --- | --- | --- | --- |
| B&W 35 mm, 3222 dpi, 1 | 29 to 11 | 30 to 34 | 0.015 to 0.017 % |
| B&W 35 mm, 2 | 48 to 36 | 52 to 58 | 0.035 to 0.036 % |
| B&W 35 mm, 3 (no confident picture) | 100 to 100 | 81 to 81 | 0.043 % |
| B&W 35 mm, 4 (no confident picture) | 4 to 4 | 55 to 55 | 0.020 % |
| B&W infrared, 3200 dpi, 1 | 45 to 35 | 243 to 253 | 0.059 to 0.060 % |
| B&W infrared, 2 | 11 to 9 | 58 to 58 | 0.011 % |
| B&W infrared, 3 | 387 to 241 | 75 to 75 | 0.018 % |
| Color negative, 3200 dpi (control) | 120 to 81 | 752 to 788 | 0.036 to 0.038 % |

Every speck that came back was checked by eye on crops: dust on plain film just inside the edge.
The texture the band used to drop (146 candidates on one infrared frame, 14 on a 35 mm frame) is
now scored out instead.

## Done (#142)

Auto finds long scratches at any angle, straight or gently curved (`dust/lines.rs`), next to
the axis-aligned scratch filter, which is unchanged:

- On the density reduced to about 800 dpi (4 x 4 pixels at 3200 dpi), a ridge (the pixel over
  both pixels about 60 microns to either side, the lesser of the two, so the dense side of an
  edge scores nothing) is averaged along 0.5 mm segments at 2 x 11 angles (running sums along
  sheared rows, in strips of columns on every core), and the strongest angle kept, in grain
  units and divided by the local roughness where the picture is rougher than grain.
- Strong pixels seed at 0.8 of the level's threshold (the reduced copy blurs a faint scratch),
  and each centre point is moved onto the scan's own peak before the line is measured.
- Strong pixels at about one angle form pieces; pieces that continue one another across gaps up
  to 0.3 mm (where texture crosses the line) are linked into a line.
- A line is kept when it is at least 3 mm long, about straight (span over length 0.75 and up),
  and the scan's density across it, averaged along it, shows a peak at most 90 microns wide at
  half height with the same film on both sides (asymmetry at most 0.3), significant along the
  line (twice the level's threshold), present in each quarter of it, at least the speck
  search's least excess, and with no other line or edge within 0.3 mm beside it stronger than
  0.15 of its contrast ("clutter").
- Lines on a frame or film edge (the straight-edge test at its middle) or wholly outside the
  pictures are dropped; marks are clipped to the pictures like the axis scratch pieces.
- `dust::lines` lists every line weighed with its cues; `Report::lines` counts the kept ones.
  The bench prints them and, with `FLEXDRUM_DUST_OUT`, writes contact sheets of the kept and the
  strongest rejected lines.

Synthetic fixture (`dust::lines::tests::scratches_at_any_angle_are_marked_and_picture_lines_are_not`,
1800 x 1500 px at 3200 dpi with grain of 0.04 D a pixel): a faint diagonal scratch (0.06 D) across
sky and rippled water 98 % covered, a curved one (radius 8 mm) 100 %; nothing marked near a
diagonal picture edge, a thin dark wire or a horizon with a bright rim, and nothing in the
ripples or foliage.

On the owner's scans at level 50 (numbers only), share of pixels marked and lines kept, before
and after:

| Scan | Marked before | Marked after | Lines kept |
| --- | --- | --- | --- |
| B&W 35 mm, 3222 dpi, 1 (the issue's scratch) | 0.017 % | 0.068 % | 1 |
| B&W 35 mm, 2 | 0.036 % | 0.036 % | 0 |
| B&W 35 mm, 3 | 0.043 % | 0.043 % | 0 |
| B&W 35 mm, 4 | 0.020 % | 0.020 % | 0 |
| B&W infrared, 3200 dpi, 1 | 0.060 % | 0.060 % | 0 |
| B&W infrared, 2 | 0.011 % | 0.011 % | 0 |
| B&W infrared, 3 | 0.018 % | 0.018 % | 0 |
| Color, 3200 dpi | 0.038 % | 0.038 % | 0 |

The issue's scratch (a faint, slightly curved diagonal across water, 0.12 to 0.2 D and 6 to 8 px
wide at half height) is marked over 6.6 mm of its length. No other line is kept.

Time: Auto detection on a simulated 10000 x 8000 px grainy scan at 3200 dpi
(`auto_on_a_large_simulated_scan` in the bench, best of 3) took 3.3 to 4.6 s before and 4.2 to
6.3 s after, measured interleaved on a machine shared with other builds (load average 37 to 77),
so the wall times are noisy; CPU time for the whole run of 3 rose from about 41 s to 44 s, about
1 s (8 %) a detection. An earlier version on the density halved each way cost about 50 % more
CPU and was dropped for this one.

## Done (#203)

Idea 4 in another form: the **texture fill** (`repair/texture.rs`), Auto's default fill. Repaired
dust looked stretched or pixelated because FlexColor's fill interpolates each pixel along the
shorter of its row and column runs (blocks), repeats 8 samples of one column as grain
(herringbone), stretches the grain of two end pixels across each run (streaks) and knows
nothing of edges. The texture fill heals each defect (long ones in overlapping 32 px pieces)
from the nearby clean patch whose ring best matches its own, plus a harmonic correction to the
ring, so grain and structure come from real film. Diagnosis, numbers and timings:
[dust-fill-quality.md](../research/dust-fill-quality.md). On synthetic defects its grain is
within 10 % of the film's (the 32 px criterion above asks 15 %), and its error on edges and
texture is 5 to 9 times lower; on 160 Mpx it takes 0.6 s at 0.1 % marked. The Dust section has
a Fill choice (FlexColor or Texture); FlexColor's detector keeps FlexColor's fill.

## Done (#219)

Auto marked small things of the picture: on a stage at 3200 dpi, the lamps, reflections,
microphone stands, cables, the truss and the stage's edge.

- What tells them from dust is blur. The camera's lens and the emulsion blurred the picture;
  dust and scratches pass only the scanner's lens. `Candidate::rise_px` is the excess density
  over its slope where the edge is steepest (the lower quartile over the edge's pixels, each
  against the densest pixel within 4 px, so a fiber's faint parts count as sharp). On nine of the
  owner's scans (color and B&W, 24x36 and 6x6, all at about 3200 dpi) it has two groups: dust
  and fibers at 2.7 to 3.6 px, picture at 4 to 10. Above 3.6 it costs score, above 4.5 the
  candidate is dropped at every level. It replaces the 20 to 80 % edge width for candidates of
  25 px and up; smaller ones have too little edge and keep that cue.
- A small speck that grew over a faint dense patch is cut back to the speck (`dense_core`), so
  the repair no longer covers the patch. A long thin candidate is not cut: it is a fiber with a
  dense knot.
- The rises are in pixels of 3200 dpi: a finer scan's are divided by its dpi over 3200, because
  the same blur on the film covers more pixels there. No finer scan was checked. In a coarser
  scan the pixels limit the sharpest edge, so less picture is told apart.
- Lines, at an angle and along the axes, get a cross-section averaged along them with each run
  centred between its half heights (`Section`): over 4 px of rise, or a tint over 0.35 for a dense line, is picture. The
  real scratches and hairs seen had 2.9 to 3.8 px and a tint up to 0.16. A
  channel near either end of the scan's range is left out of the tint. The parts of an axis line
  that several bands show are judged as one line.
- A line that goes on as a picture's line past something in front of it, or that meets another
  end to end at a corner, is the picture's (`join_picture_lines`), if one of the two shows it is
  picture by its section, or at a corner by a held end. A kinked hair and a scratch that an
  object interrupts show neither.
- At level 50, all 12 lines marked on the five stage scans were picture and none is marked now;
  the one real line on the four others still is. Still marked at times: short sharp pieces of
  strings and cables, about ten on the five stage scans.

## Done (local noise, 2026-12-30)

The speck search measures its noise at places 6 mm apart (256 to 1024 px) and interpolates
between them (`dust::SpeckNoise`), instead of using the central 1024 px square for the whole scan.
On a Flextight Photo scan at 1600 dpi that square held the subject, a torn strip and coarse
texture, so its noise was 0.044 D against 0.020 D on smooth ground beside it, and specks under
about 0.17 D there were missed that FlexColor's detector marks.

- A place's level is never above the central crop's, so rough picture is searched as before (the
  score weighs its texture), and never under a quarter of it.
- Scratches, the texture cue and the black-and-white tint still use the central crop.
- At level 50, on three color negatives from the Photo (numbers only):

| Scan | Specks kept before | After | Marked before | After |
| --- | --- | --- | --- | --- |
| 35 mm, 1600 dpi | 306 | 502 | 0.094 % | 0.157 % |
| 35 mm, 3200 dpi | 666 | 1459 | 0.085 % | 0.203 % |
| 6x4.5, 800 dpi | 75 | 99 | 0.057 % | 0.078 % |

  On the 1600 dpi scan, marked pixels on the smooth ground rose from 506 to 2456, and on the
  coarse texture they stayed at 211. The new marks looked at on a crop were specks. Of the 1047 specks kept
  before, 45 are no longer kept: a lower noise level lets a speck grow into the film around it,
  which changes its cues or makes it too big.
- Checked on six 848 scans at 3200 dpi, level 50 (2026-12-31):

| Scan | Specks kept before | After |
| --- | --- | --- |
| 6x6 color, beach | 6718 | 7093 |
| 6x6 color, beach | 3418 | 4454 |
| 35 mm color, stage | 227 | 487 |
| 35 mm color, stage | 1755 | 1996 |
| 35 mm black-and-white, coast | 23 | 32 |
| 35 mm black-and-white, coast | 47 | 73 |

  Of up to 40 new marks from each scan, looked at on crops, nearly all were small specks. On the
  stage scans some were at the level of the grain, and on one black-and-white scan one mark was a
  detail of the picture beside a post. 64 spots marked before had no mark after. Simulated even
  grain at 3200 and 8000 dpi, with and without a strip of clear film beside it, gave no marks.
- No real 8000 dpi scan was checked.

## Decisions

- Scoring sits after today's tests (size, isolated and neutral): it can only remove marks, so
  recall can only fall where a score is low, and the gates stay as they are.
- (Until #219, and now for candidates under 25 px.) Edge sharpness is judged against a fixed 2.6 px (20 to 80 %), weighed by how point-like the
  profile is: the 848 zooms to each dpi, so its spread in pixels is about constant; measuring it
  per scan was unstable. At preview sizes the cue weakens and previews may mark a little more.
- Frame edges: frame detection's pictures are used only at confidence 0.5 and above and at least
  0.8 cm a side (a wrong frame would drop real dust), plus a local test for a straight density
  step of 0.45 D along about a millimetre on both sides of the candidate, and the scan's border.
- Specks are dropped only outside the detected picture (#163; until then also within
  detection's precision of its edge, one pixel of its 1400 px work copy: 3.5 to 6 scan pixels on
  35 mm to 6 x 7 frames), not in a 0.5 mm band inside it (#141). Of the issue's ideas this is the one that keeps the most
  dust without bringing texture back: the band was dropping real dust 5 to 65 px inside the
  frame, while the picture texture it also dropped scores far below any level's cut (under 0.11
  on the B&W 35 mm frame), so scoring already handles it; the straight-edge test still covers
  the frame edge's own structure. A narrower band would still drop dust in it, and keeping only
  high scores inside the band would drop dust scored 0.4 to 0.6 there and add a second cut
  that Level does not set. Scratch pieces keep the 0.5 mm band: they are not scored, so the band
  is what keeps lines along a frame edge out.
- The RGB term is applied only when the grain's chroma noise is under half its luminance noise
  (B&W), and is small (at most 0.4 of the logit): the larger validation (idea 7) is not done, and
  on the owner's frames it changes at most 2 kept specks per frame.
- Level sets the least score as 0.8 x (1 - level): 0.4 at the default 50, none at 100.
- Stars of the scanner's own blur size (sigma at or below about 2 px at 3200 dpi) look like
  small dust on every cue here; the fixture's stars are 2.5 to 3.5 px.
- Nothing new is stored: the score is recomputed from the scan.
- Scratches at any angle (#142) are a separate search on a reduced density rather than more
  directions of the axis filter: a scratch 6 to 8 px wide needs a ridge reaching 60 microns,
  and reducing to about 800 dpi keeps the signal of a line along its length at a sixteenth of
  the work (halving cost about 50 % more CPU than Auto had). The
  axis filter stays for thin lines along the transport, so its marks and FlexColor's
  detector are unchanged.
- The averaged ridge's noise is one value for all angles, the lower quartile of 12 angles on
  the central crop: on grain every angle gives the same, while picture lines and texture along
  some angles (a horizon, water) would make those angles deaf.
- What tells a scratch from a picture line is mostly "clutter": on the owner's scans, every long
  thin dense line of the picture 3 mm or longer (shorelines, roads, piers, object outlines) had
  another line or edge beside it at 0.2 to 1.7 of its contrast, the issue's scratch 0.07.
  Asymmetry (0.3) drops edges with a rim. A dense, symmetric, straight line of the picture alone
  on plain film (a sunlit cable on a negative, a dark wire on a slide) can not be told from a
  scratch by these cues; its ends tell it (#181, below).
- Linking pieces across 0.3 mm gaps is what keeps a scratch across texture whole: where ripples
  cross it, their angle wins the per-pixel maximum, so the line breaks into pieces.
- The fill (#203) is a healing step per piece (one source offset found on a ring of clean
  pixels, plus a harmonic correction) rather than a smooth layer plus synthesized grain: copying
  real film nearby brings structure and grain together, needs no grain model, and stays exact
  across bands and tiles because it reads only unmarked pixels.
- The fill follows the detector unless chosen (FlexColor's detector, FlexColor's fill), so
  FlexColor mode is unchanged; the choice is its own Flexdrum key.

- A line's ends tell a picture's line from a scratch (#181): wires and cables end where
  something holds them (the picture's edge, a pole, a roof, a tree), a scratch ends anywhere in
  the film or runs on past the picture. Colour would only help on colour film, and sharpness
  not at all: at 3200 dpi the camera's blur on the film is about the scanner's own.
- Light lines need a free end seen, dense ones are dropped only when both ends are seen held:
  dark wires against the sky are common on negatives, while the dense lines kept so far on the
  owner's scans were all scratches, so a dense line keeps the benefit of the doubt.
- Following a line into texture (rather than linking pieces across longer gaps or lowering the
  piece length): averaging the profile along half a millimetre where the line must be cancels
  texture crossing it, while any looser linking finds lines in the texture itself.

## Done (#181)

The #142 follow-ups, in `dust/lines.rs`:

- **Light scratches.** The line search runs a second time on the density turned over, for
  lines less dense than the film (emulsion scratches, which take silver or dye away). The same
  tests apply, plus the ends below.
- **Ends.** Each end of a line is free (the film within 0.3 mm beyond it is like the film beside
  its last half millimetre, within the line's contrast; or it is outside the pictures, so the
  line crossed a picture's edge), held (within 0.5 mm of the scan's border, at a picture's edge,
  or where the film beyond differs by more than the line's contrast) or unknown (beyond the rows
  its band holds, then taken from the same line in the next band). A dense line held at both
  ends (a cable from border to border or to a pole) is dropped; a light line is kept only with
  a free end (so a dark wire on a negative is not marked).
- **Through texture.** A line that passes every test on plain film, from 1 mm long, is followed
  past each end for as long as the mean profile across its path, over half a millimetre at a
  time, shows a peak of at least half its contrast within two pixels of where it should be
  (two misses bridged). The 3 mm least length is then judged on the whole line.
- `Line::light` and `Line::ends` report this; the bench prints them.

Synthetic fixture (`dust::lines::tests::light_scratches_and_scratches_through_ripples_are_marked_and_cables_are_not`,
1800 x 1500 px at 3200 dpi with grain): a light scratch (0.08 D less dense) across plain sky
100 % covered; a dense scratch (0.08 D) running from the sky into fine ripples as dense as it
every 3 to 6 rows 97 % covered (none of it was marked before); nothing marked on a cable from
border to border, a cable to a pole or a dark wire, and nothing in the ripples. #142's fixture
still passes (its diagonal 98 to 100 %).

On the owner's scans at level 50, lines kept before and after (numbers only): the #142 scratch
is kept as before; one B&W 35 mm frame has three faint parallel emulsion scratches across its
sky, of which two are now marked over 6.5 and 15.3 mm (0.043 to 0.166 % of the frame marked); the other
six scans are unchanged, with no line kept. No picture line is newly marked.

Cost, on the simulated 10000 x 8000 px scan (`auto_on_a_large_simulated_scan`, two interleaved
rounds on a machine shared with other builds, load average 50 to 85): CPU time for a run of 3
detections went from 36 to 39 s to 43 to 44 s, about 2 s (15 %) a detection, nearly all of it
the second search; wall time (best of 3) 5.2 to 5.3 s before, 5.2 to 5.8 s after. Peak memory
of an 80 Mpx Auto export is unchanged (28.7 to 29.4 % of the scan added before, 25.1 to 30.8 %
after): the light search reuses the band's reduced copy, turned over in place.

## Done (#163)

- **Dust within detection's precision of the edge.** Specks are dropped only outside the detected
  picture. Inside it, the straight-edge test and scoring already handle the frame edge. On the
  owner's confident frames, the detected edges lie within about 2 px of the full-resolution step
  (4 px at most).
- **Frame detection's edge lines** (`detect.rs`) start from the line through two edge points
  that the most points lie near, not a least-squares fit of all of them. Picture detail along
  part of an edge used to tilt the first fit so far that the edge was lost (three of four sides
  on one 35 mm frame). An edge holding a fifth of the samples, not three tenths, now counts.
- **A side with no edge found**, not at the scan's border, scales a picture's confidence by 0.6.
  Its extent there is a guess: picture as clear as the base runs on. That keeps a frame found at
  half its width from becoming confident (#292).

Synthetic: `dust_inside_a_frame_edge_is_kept` adds 5 specks 3 to 5 px inside a soft bottom edge,
with the fixture's precision at 5 px: 5 of 5 kept, 0 of 5 before. `edge_line_ignores_detail_along_one_end`
and `a_side_with_no_edge_is_not_confident` (0.83 without the rule) cover detection.

On the owner's B&W scans at level 50 (numbers only), detection confidence, kept specks and share
marked, before and after:

| Frame | Confidence | Kept | Marked |
| --- | --- | --- | --- |
| B&W 35 mm, 3222 dpi, 1 | 0.92 to 0.94 | 34 to 34 | 0.068 % |
| B&W 35 mm, 2 | 0.94 to 0.95 | 58 to 58 | 0.036 % |
| B&W 35 mm, 3 | 0.42 to 0.72 | 81 to 78 | 0.166 to 0.162 % |
| B&W 35 mm, 4 (half the picture found) | 0.44 to 0.42 | 55 to 55 | 0.020 % |
| B&W infrared, 3200 dpi, 1 | 0.63 to 0.88 | 253 to 256 | 0.060 % |
| B&W infrared, 2 | 0.92 to 0.93 | 58 to 58 | 0.011 % |
| B&W infrared, 3 | 0.76 to 0.90 | 75 to 75 | 0.018 % |

- The 3 specks 3 to 6 px inside the edge on the first infrared frame are kept (checked by eye on
  crops). No other candidate within 6 px inside an edge is newly kept. On the third 35 mm frame,
  15 candidates on the frame's own edge structure, 0 to 6 px inside it, score up to 0.83; the
  straight-edge test drops every one (steps of 0.85 to 1.3 D).
- On the third 35 mm frame, now confident, 3 specks 24 to 36 px outside the picture (rebate
  dust) and one scratch piece in the rebate are dropped. Nothing new is marked along any frame
  edge.
- The fourth 35 mm frame is the open-side case: water as clear as the base hides half the
  picture, so it stays below 0.5 and its edge dust is still left to scoring (#292).

## Done (power lines on a negative)

Auto marked the overhead wires on a 24 x 36 colour negative at 8000 dpi (a church tower under
power lines) as light scratches, and the fill erased them. The search lost each wire where
something crossed it (an insulator where the wire goes on thinner, the edge of a roof the wire
passes in front of), and the piece up to there had a free end in the sky.

- **The line goes on.** An end that the film beyond would call free is now held when the same
  line shows again on the straight path past it: between 0.3 and 3 mm out, the mean profile
  across the path over half a millimetre at a time has a peak of the line's sign, at least 0.3
  of its contrast (and at least the speck threshold's least density), near the path (2 px plus
  about 1 px for each 2 mm out, for the direction's error) and with the same film each side.
  A wire's contrast falls from roof to sky by about this much. A path that leaves the band's
  rows first gives an unknown end, taken from the next band as before.
- **Pieces of a picture's line.** A line kept by its ends that lies, for half its points or
  more, within a few pixels of a line of the same sign dropped as held is the same line (found
  twice, or in a piece along a roof) and is dropped too.
- On the owner's scan: at the view's size (1559 x 2400) the kept lines went from 5 (all wires)
  to 0, the marked pixels from 22,106 to 7,826; on a full-resolution 5200 x 5200 crop of the
  wires, from 2 lines and 61,214 px to no lines and 1,043 px (specks).
- New fixture `dust::lines::tests::wires_through_insulators_and_across_roofs_are_not_marked`:
  a wire that goes on thinner past a small insulator (902 px marked before, 0 now), a wire
  across a roof (0 before and after), and a light scratch ending in the sky (100 % marked).

## Follow-ups

- A scratch wholly inside dense texture, with no stretch on plain film to start from, is still
  not found; one that reaches plain film is followed into it.
- A wire that truly ends in plain sky (a loose end) is still marked, and a dense scratch at an
  angle held at both ends (across a frame cropped at its edges) is dropped like a cable.
  A scratch broken in collinear pieces whose outer ends are both held (by the frame's edges) is
  now dropped like a wire.
- Ideas 2, 3, 5 and 6: lighter colored scratches, learning from brush edits, the optional LaMa
  fill, and the downsampled pyramid if detection becomes the bottleneck.
- The viewer at fit first repairs its working copy at the copy's dpi, which finds more than
  the export (#203 measured it), then shows the whole scan's repair box-downscaled as the copy
  is (`SharedRepair::view_repair`, #218), which equals the export's repair downscaled. Under
  the Reduced tile cache it keeps its own repair.
- Idea 7, the B&W RGB-cue validation with labels (the bench's CSV is the tool); until then the
  RGB term stays small.
- Acceptance criteria not yet met or measured: every dust speck of the pilot's labeled set kept
  (no labeled set in the repo; visual checks only), no visible dust left in the color crops and
  a blind A/B, a blind comparison of the fills (contact sheets made, not judged blind), learning
  from edits, and the B&W validation's numbers.
