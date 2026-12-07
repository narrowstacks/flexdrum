# Advanced dust removal without infrared (Proposed)

Status: Proposed | Size: L | Group: Image processing and color
Depends on: dust-and-scratch-removal (detectors, repair), #107 (whole-scan repair, `repair::Patch`),
#111 (editable dust masks with a brush); channel-registration for the B&W chromatic experiment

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
  - B&W: the 848 always scans RGB, and B&W 3F files keep all three channels. Silver and opaque
    dust are both near neutral, so color will not find ordinary dust. It might find dyed lint,
    stains, and base-side dust through chromatic aberration. Untested; no prior art found.

## Implementation ideas

Keep FlexColor's detector and repair unchanged (parity and golden tests). Everything below is in
Auto and the Flexdrum repair path.

1. **Candidate scoring for Auto.** Keep the DoG candidates (seed threshold lowered a little) and
   compute per component:
   - edge width per side, compared with the scanner's edge spread at this dpi (measured once from
     a sharp edge, e.g. the frame edge or holder);
   - interior variance over the grain variance expected at that density;
   - opacity: fraction of pixels at or below the dark-noise limit (a bounded reading, as the
     densitometer defines it);
   - neutrality (exists), with each channel weighted by its own noise;
   - shape: area, elongation, curvature, orientation relative to the transport direction.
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
7. **B&W chromatic experiment (before any B&W-specific code):**
   - Data: real B&W silver negatives scanned as raw 3F (RGB kept), at 3200 dpi and the
     highest dpi available; a chromogenic B&W (XP2) and the owner's color negative as controls.
     The simulator cannot validate this: it has no dust physics. It can only test the plumbing.
   - Labels: on two to four frames, mark about 200 dust, lint and hair candidates and about 200
     picture-detail candidates (stars, highlights, hair in the picture) with the #111 brush, or a
     small label file.
   - Correct the global R/B offset first (channel registration), or the trilinear line gap will
     look like chromatic aberration.
   - Features per candidate:
     - chroma of the excess density (`D_R - D_G`, `D_B - D_G` over the surround), in units of
       the grain's own chroma noise;
     - edge width per channel and its R vs B difference;
     - per-channel centroid shift;
     - plus the luminance cues of idea 1.
   - Measure: ROC AUC per feature, and false positives at 95 % recall for luminance cues alone
     vs luminance plus RGB cues. A `flexctl` subcommand or an ignored test that writes a CSV is
     enough.
   - Decision: build RGB cues for B&W only if they cut false positives at 95 % recall by a
     third or more, or find lint the luminance cues miss. Otherwise record the negative result
     here and stop.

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
- B&W RGB cues may be too weak to matter (research §6.4 rates them low to moderate). The
  chromatic-aberration cue for base-side dust is untested and may sit below grain noise.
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
- The B&W experiment's result (positive or negative) is recorded in this file with its numbers.
- FlexColor detector output and golden tests unchanged.
