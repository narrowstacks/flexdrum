# Dust and scratch removal without an infrared channel

Research report, 2026-12-06. Scope: the best current ways to find and remove dust, lint, hair and
scratches using only the visible scan (RGB, or gray made from RGB), for color and black-and-white
film, and what of that Flexdrum can use on Flextight scans. Roadmap item:
[../roadmap/advanced-dust-removal.md](../roadmap/advanced-dust-removal.md). Existing work:
[../roadmap/dust-and-scratch-removal.md](../roadmap/dust-and-scratch-removal.md).

Evidence tags as in the rest of the docs: **confirmed** (primary source or our own code),
**inferred** (reasoned from confirmed facts), **unverified** (secondary source or not checked).

## Summary and recommendations

Flextight scanners have no infrared channel (section 1), so every method here works on visible
data. That is the normal case for silver B&W film anyway, where infrared cleaning fails on every
scanner. The hard problem is not filling a speck; it is telling a speck from small dense picture
detail (stars, specular highlights, catchlights, hair in the picture) while ignoring grain.

Recommendations, in order of value for effort:

1. **Add more physical cues to the Auto detector, scored per candidate.** Auto already uses
   size, local contrast against grain noise, "denser than every direction around it" and
   neutrality. The research points to four more that do not need IR (section 3):
   - **edge sharpness:** dust lies on the film and is imaged only through the scanner lens,
     while picture detail went through the camera lens and the emulsion first, so dust edges are
     steeper at high dpi;
   - **no grain inside:** an opaque speck has no grain texture inside it;
   - **opacity:** a speck at the dark-noise floor (a bounded reading) is denser than the film
     can render. This only works for large specks: on the owner's B&W negatives at 3200 dpi,
     dust never reached the floor (section 6.5);
   - **shape:** fibers are long and curved, scratches are straight and follow the transport
     direction, and stars and highlights are round and shaped like the lens blur.
   Combine them into one score with a threshold the Level slider sets. Cheap and deterministic.
2. **Learn from the user's own corrections.** #111's brush strokes are labels (missed dust,
   false dust). A small per-candidate classifier (logistic regression or boosted trees on the
   cues above) trained on them gets better per user and per film stock. It runs locally in
   milliseconds per candidate, so it is fine at 100+ Mpx. A full-image segmentation network is
   not worth it yet: the best published one for film damage reaches IoU 0.26 (section 4.3).
3. **Fill in two layers for anything wider than a few pixels.** Inpaint the smooth picture with
   a fast diffusion or coherence-transport fill, then add grain synthesized from the ring around
   the defect. This fixes the main weakness in the roadmap (run fill smears texture across specks
   wider than about 8 px) without any model weights. Keep the classic fill for FlexColor parity.
4. **Optional learned fill for large defects only:** LaMa (Apache-2.0) given Flexdrum's mask,
   run on crops around each defect, was the best of eight methods on 4K film scans (section 4.4).
   Opt-in, local, never for specks. Do not use diffusion inpainting: too slow (over 12 minutes
   per 256 px patch for RePaint) and prone to inventing content.
5. **B&W from RGB scans: a small help, not a detector.** The 848 always scans RGB, and a 3F
   keeps all three channels for B&W film too (**confirmed**). A pilot on seven of the owner's
   silver B&W 3F scans (section 6.5) showed dust slightly warmer than the silver: AUC 0.69
   alone. Added to luminance cues, it raised AUC from 0.84 to 0.88 and cut false positives at
   90 % recall from 103 to 81 of 247. Channel shifts (a focal-plane sign) showed nothing at
   3200 dpi. Use it as one extra term in the score, and confirm it on more labeled data first.
   The same pilot showed that Auto marks 0.1 to 1.3 % of these B&W frames, mostly grain,
   highlights and frame edges, so candidate scoring matters more on B&W than any color cue.
6. **Emulsion scratches can be less dense, not more.** A scratch that removes dye from a color
   negative transmits more light in some channels. Both current detectors only look for
   denser-than-surround defects. Add a colored, lighter-line detector for color negatives.

Not recommended: importing IR planes from other scanners' files (worth a separate item only if
users ask), a hardware IR modification (no known path), diffusion models, and an automatic
whole-scan pass of any learned model.

## 1. Flextight hardware: no infrared

- **The 848 delivers three channels per pixel, RGB, 16-bit pixel-interleaved, no fourth plane**
  (`docs/re/scan-flow.md` §3.2, **confirmed** from FlexColor's `NextLine`). The CCD is
  trilinear, 7992 pixels per row (§0), with R, G and B rows 12 lines apart (§3.3). A raw 3F's
  IFD0 is always 3 samples, Photometric RGB (`docs/re/3f-format.md` §4.1, **confirmed**).
- **Hasselblad's X1/X5 brochure** lists the optical sensor as "CCD (3x8000)" and says the cold
  cathode light tube "produces very little infrared waves" (**confirmed**, [H1]). It lists dust
  removal as "Software based" for the X1 and "Hard- & software" for the X5, and the hardware
  part is the X5's "Light condensator", not infrared (**confirmed**, [H1]). A hands-on review of
  the X5 says it has no infrared (ICE) dust removal and the condenser only partly makes up for
  it, softening small particles (**unverified**, secondary, [F1]).
- **Whether the 848 has a diffusing condenser is unverified.** A retailer listing of the 949,
  the 848's sibling, credits a diffuse light source with reducing dust visibility (**unverified**,
  [A1]).
- **No route to IR from Flextight hardware is known.** It would need a different lamp and a
  sensor row or pass with IR, and the lamp is chosen for low IR output. **Inferred**: not worth
  pursuing.

FlexColor's own dust tool (ported as `repair.rs`, retail name FlexTouch, **inferred**) is
therefore software only, as the roadmap already says.

## 2. Infrared cleaning in one paragraph (background only)

Digital ICE scans a fourth pass in infrared. Color dyes are nearly transparent to IR, while dust
blocks it and scratches scatter it, so the IR image is a map of defects. The visible channels
are divided by it where the defect only dims the light. Where the IR signal is lost, the map
marks the region for a fill (US 5,266,805, Edgar, filed 1992, expired, **confirmed**, [P1]).
HP's dark-field patent finds defects from light they scatter into an otherwise dark path
(US 5,969,372, expired, **confirmed**, [P2]). IR fails on silver B&W, because silver blocks IR
like dust. It also struggles on Kodachrome, whose cyan dye absorbs IR, while chromogenic B&W
(C-41) works ([W1], **unverified** secondary, consistent with the patent's dye argument).

**What non-IR methods borrow from IR:**
- detect, then fill only the mask; never filter the whole image;
- treat dust as a neutral, multiplicative attenuation that can sometimes be divided out at
  faint edges instead of replaced;
- grow the mask slightly, since IR masks are dilated to cover halos.

## 3. The core problem: dust or detail?

In scan (transmission) space dust always blocks light, so it is **denser** than its
surroundings on negatives and slides alike. Flexdrum detects on the linear scan before
inversion, which is right. A dust speck is bright in a positive made from a negative and dark in
a slide. The same is true of a star on a negative, a specular highlight or a catchlight, which
is why both of Flexdrum's detectors flag them (`dust.rs` module docs; dust roadmap,
"Auto false positives on dense picture detail").

Cues available without IR (strength is **inferred** from the physics unless a source is given):

| Cue | Why it works | Strong when | Fails when |
|---|---|---|---|
| Local contrast vs grain noise (FlexColor's k sigma; Auto's DoG over noise) | Dust stands out more than grain at its scale | Smooth areas | Dense textured detail |
| Size range (10 to 300 microns) | Dust and lint have physical sizes | Always, as a gate | Picture detail of the same size |
| Denser than all directions | Picture lines continue somewhere | Specks inside smooth areas | Dust touching dense picture edges |
| Neutrality across channels (Auto) | Opaque dust attenuates all channels equally; dye detail does not | Color film | B&W (silver and the dye image are near neutral too) |
| **Opacity** (reading at the dark-noise floor, a bounded reading) | Dust is opaque; film has a finite Dmax | Large specks, high dpi | Measured to fail on the owner's B&W negatives at 3200 dpi: dust reached only D 0.8 to 2.1 (section 6.5). Slides with deep shadows |
| **Edge sharpness** (edge width compared with the scanner's own edge spread) | Picture detail passed through the camera lens and emulsion blur; dust only through the scanner | High dpi (3200 and up), dust on the emulsion side | Low dpi; dust on the base side, slightly out of focus |
| **Flat interior** (variance inside the blob vs grain variance) | An opaque blob has no grain in it | Specks larger than about 5 px | Small specks |
| **Shape** (elongation, curvature, orientation) | Fibers curve; scratches run along the transport; stars are round and shaped like the lens blur | Fibers, long scratches | Round dust vs round stars (use other cues) |
| Lighter, colored thin line | Emulsion scratch removed dye | Color negatives | B&W |
| Roll and session statistics | The same film stock has a known grain level and density range | Batches | One-off frames |

No single cue separates every case. A per-candidate score that combines them is the usual
answer in the restoration literature: detect candidates generously, then classify. For example,
Kokaram's Bayesian treatment of missing data for film archives [K1], and SilverFast SRDx's
"Detection" and "Tile size" controls (**unverified**, user reports [S2]).

## 4. Methods

### 4.1 Classical detection

- **Local statistics (FlexColor):** pixel darker than the local mean by k standard deviations
  in all channels. Simple and fast, but the window size is tied to dpi, so it misses specks
  larger than the window (measured in the dust roadmap: misses at 1800 dpi), and it flags grain
  at high levels.
- **Morphological top-hat / closing residue:** the image minus its grey-level closing (or
  opening, by polarity) with a disk larger than the largest dust. It finds compact dense blobs
  of any shape up to the disk size, and is linear in pixels with van Herk/Gil-Werman
  filters. It responds to every small dense feature, so it needs the cues above. Standard
  technique; no single primary source chosen.
- **Rank-order impulse detectors** such as ROAD (rank-ordered absolute differences [G1]): good
  for 1 to 2 px specks against grain and cheap. They do not scale to larger dust.
- **Median-with-threshold** (Photoshop Dust & Scratches): replaces any pixel that differs from
  the local median by more than a threshold. It blurs fine detail across the whole image, which
  is why the "detect, then fill only the mask" design wins.

### 4.2 Multi-scale and frequency methods

- **Scale-space blob detection** (difference of Gaussians or Laplacian of Gaussian with automatic
  scale selection [L1]): what Auto does. Normalizing each scale by its own noise level (Auto's
  MAD) is the grain-aware part, and it is right: grain is strongest at the finest scales.
- **Wavelet or pyramid decomposition:** separate grain (fine scales) from picture (coarse
  scales) and look for dust as energy that persists across several fine-to-middle scales at one
  place, which grain does not. darktable's retouch tool exposes the same split for manual work
  [D1].
- **Line detectors for scratches:** oriented ridge filters averaged along the line; Joyeux,
  Buisson and Besserer model a vertical scratch as a damped sinusoid profile across columns and
  detect it per column [J1]. Auto does the ridge-and-average version. Motion-picture methods that
  use neighboring frames (most of Kokaram's work [K1]) do not apply to stills.

### 4.3 Learned detection

- **Ivanova, Williamson and Henderson (Eurographics 2023)** [I2] is the most relevant: real 4K
  damaged scans with expert restorations, a statistical damage simulator
  (FilmDamageSimulator, MIT), and a U-Net segmentation trained on simulated damage.
  Their best segmentation reaches IoU 0.256 and F1 0.408 on real damage; the damage detectors of
  "Bringing Old Photos Back to Life" and DeepRemaster score under 0.02 IoU on the same test.
  Their conclusion: current learned methods "perform well below the level required to be
  competitive with professional hand restoration", and models trained on low-resolution patches
  "performed very poorly when applied patch-wise" (**confirmed**, [I2]).
- **Ivanova et al. 2022** trained a blind U-Net with a perceptual loss to remove dust and scratches
  directly [I1]; retrained on simulated damage it came second in [I2].
- **Microsoft "Bringing Old Photos Back to Life"** (CVPR 2020, MIT) [B1] targets prints with
  scratches, and transfers poorly to film scans per [I2].
- **Commercial:** Topaz Photo "Dust & Scratch" (AI, local on Apple Silicon with 16 GB RAM or
  cloud; "can remove details from the image") [T1]. Adobe Lightroom/Camera Raw "Dust" in
  Distraction Removal (2025) detects sensor dust automatically [AD1]. Adobe staff said scanned
  negatives are "not in the scope" [AD2], and users report it finds nothing on B&W negative scans
  (**unverified**, forum).

Takeaway: a whole-image learned detector is not yet better than a well-built classical detector
plus user correction, and it is costly at 100+ Mpx. Learning is most useful as a small
classifier over classical candidates (section 10).

### 4.4 Filling (inpainting)

| Method | Idea | Good for | Artifacts |
|---|---|---|---|
| FlexColor run fill (`repair.rs`) | Brightest-pair mean, then runs interpolated with texture from above | Specks up to about 8 px | Smears texture on wider areas |
| PDE diffusion (Bertalmio et al. [BE1]; Navier-Stokes) | Propagate isophotes inward | Thin scratches | Blurry inside; no grain |
| Fast marching (Telea [TE1], in OpenCV) | Weighted propagation in distance order | Specks, thin lines; very fast | Blurry; no grain |
| Coherence transport (Bornemann and März [BM1]) | Telea plus edge direction | Lines and edges crossing a defect | No grain |
| Exemplar (Criminisi et al. [CR1]) | Copy patches by priority along structure | Medium areas with texture | Repeated patches; slow if global |
| PatchMatch [PM1] (basis of Photoshop Content-Aware Fill) | Fast approximate nearest-neighbor patches | Medium to large areas | Can copy wrong content; tune search radius |
| LaMa [LA1] (Apache-2.0) | CNN with Fourier convolutions, given a mask | Large defects; best in [I2] | Needs weights (about 200 MB, **unverified**); can soften grain; GPU helps |
| Diffusion (RePaint [RP1], Stable Diffusion) | Generative sampling in the mask | Not recommended | RePaint over 12 min per 256 px patch; SD "fails to inpaint the damage" [I2]; hallucination |

**Grain-aware fill** (recommended, **inferred** from the above): split the area around a defect
into a smooth layer and a grain residual (e.g. a Gaussian or guided blur at the grain scale),
fill the smooth layer with coherence transport, then fill the residual by sampling grain patches
from a ring around the defect that has the same density, since grain amplitude depends on
density. That gives correct structure and texture at the cost of a fast fill, and stays
deterministic. [I2] notes that methods that leave pixels away from the defect untouched score
better, which also argues for mask-and-fill.

Cost on 100+ Mpx scans: fills scale with the masked area, not the image. For the detection
side, Auto took 1.2 to 2.8 s and Classic 0.1 to 0.7 s on the 15 to 40 Mpx scans of section 6.5
(release build, all cores, the owner's Mac), so roughly 7 s per 100 Mpx for Auto (**inferred**
by scaling). Dust masks are about
0.1 % of pixels on the owner's scan (dust roadmap), roughly 100,000 pixels for 100 Mpx, split
into thousands of independent components that run in parallel. Detection is the full-image cost.

## 5. Color film

- **Neutrality is the strongest color cue.** Dust and opaque lint attenuate all channels equally,
  so in density space the speck's excess is equal in R, G and B. Picture detail on color film is
  made of dyes with different spectral densities, so its excess is rarely equal. Auto already
  tests this ("about equally denser in each channel").
- **Use per-channel noise.** The blue channel of a color negative is the noisiest (orange mask,
  weak light). Weight each channel's evidence by its own grain noise instead of averaging
  densities first (**inferred**).
- **Emulsion scratches are colored and can be lighter.** A scratch that removes the top
  (yellow-forming) layer of a negative lets more blue through: a thin line *less* dense in one or
  two channels (**inferred** from the layer order; unverified on real scans). Base scratches
  refract light and show as dark or bright-edged neutral lines. Both detectors look only for
  denser defects.
- **Slides:** dust is dark on a slide and on the positive. Deep shadows reach the noise floor
  like dust, so opacity is a weak cue there; edge sharpness and the flat-interior test matter
  more.
- **Kodachrome and other problem films:** Kodachrome's dyes defeat IR, not visible methods;
  for Flexdrum it is just another slide. Old faded or stained film can have colored stains that
  are not neutral; keep them out of the dust mask (they are a color problem).

## 6. Black-and-white film

### 6.1 Silver vs chromogenic

- **Silver B&W** (Tri-X, HP5, T-Max, Delta, Fomapan...): the image is metallic silver, which blocks
  IR like dust, hence no IR cleaning on any scanner [W1]. Silver grain is coarser and has more
  contrast than dye clouds, so grain-scale false positives are the main risk at high dpi.
  Silver images also scatter light, so how diffuse the light source is changes both grain and
  dust visibility (the Callier effect, **unverified** secondary).
- **Chromogenic B&W** (Ilford XP2, Kodak BW400CN): a dye image, so IR cleaning works elsewhere.
  For Flexdrum it behaves like a color negative with a near-neutral dye image. The neutrality test
  loses power, but the dye clouds are softer than silver grain.

### 6.2 Polarity

On a B&W negative, dust is dense in the scan and **white** in the positive; on a B&W slide or
direct positive it is **dark**. Flexdrum detects in scan density, so one detector serves both.
The visual weight differs: white specks in a negative's positive are what users see first.

### 6.3 What the gray path does today (confirmed from the repo)

- The 848 always scans RGB. FlexColor converts to gray in the output line handler (`RGBToGray`,
  `0.2125 R + 0.7154 G + 0.0721 B`) (`docs/roadmap/black-and-white.md`, `color.rs`). Print and
  Flat use a gray mix (luminance or one channel).
- Raw 3F files store the RGB scan whatever the Mode (IFD0 is 3 samples, `docs/re/3f-format.md`
  §4.1). **So a B&W 3F keeps all three channels.**
- The dust repair runs on the linear RGB scan before any engine (dust roadmap), so Auto already
  sees three channels on B&W. The neutrality test passes nearly everything there, so on B&W
  Auto falls back on its other cues.

### 6.4 Using the RGB scan of a B&W negative

The question: do dust, lint and hair differ from the silver image across R, G and B?

Physical expectations (**inferred**; no prior art found that uses RGB scans of B&W film for
dust detection, see below):

| Effect | Expected signal | Expected strength |
|---|---|---|
| Opaque dust, hair | Black in all channels: as neutral as the silver | Little from color. Measured: a small warm tint, AUC 0.69 (section 6.5) |
| Dyed lint fibers (cotton, synthetics, 10 to 20 microns, partly transparent) | Colored attenuation: one channel less dense | Useful for colored lint; clear fibers show nothing |
| Fine silver is not perfectly neutral (fine grain looks warmer; toning; residual antihalation dye on T-grain film) | Picture density has a smooth, density-dependent tint | Gives a per-frame "silver color line" that dust off it can be measured against |
| Dust on the base side (film base about 100 to 200 microns thick) | Slightly defocused, and the lens's longitudinal chromatic aberration defocuses R and B differently: edge width differs per channel more than for picture edges | Unknown; only at high dpi, and only after correcting the trilinear R/B offset ([channel registration](../roadmap/channel-registration.md)) |
| Wavelength-dependent scattering at particle edges | Faint colored fringes on translucent particles | Likely below grain noise for particles over 10 microns (geometric scattering is nearly color-blind) |
| Base fog and stain colors | Stains (fixer, water marks) are colored and broad | Helps keep stains out of the dust mask more than find dust |

Prior art: none found that uses RGB scans of B&W film to find dust. The closest are the dark-field
patent [P2] (a second illumination that only defects respond to) and IR-to-red-channel
regression on scanners that have IR [U1] (**unverified** forum). Using the blue or red channel as
a "pseudo-IR" does not work: silver absorbs every visible band, so no visible channel sees
through the image (**inferred** from [W1] and [P1]).

**Assessment before measuring:** low to moderate promise. Color should not find ordinary opaque
dust on silver film, which is most of it. It may help with colored lint and with telling stains
from dust. The chromatic-aberration cue for base-side dust is the only new geometric signal.
Section 6.5 measures these cues.

### 6.5 Pilot measurement on the owner's B&W scans

**Test set:** seven of the owner's silver B&W negatives, all raw 3F from an 848 (FlexColor
4.8.13, film type B&W negative), all 16-bit RGB:
- four 35 mm frames at 3222 dpi (about 3150 x 4800 px);
- three frames on infrared B&W film at 3200 dpi (about 7200 x 5450 px), saved as `.tif`.
"IR" here is the film's sensitivity when the picture was taken (the name is **inferred** from the
file names). The developed negative is ordinary silver, so infrared cleaning would fail on it
like any silver film.

The files are private. No pixels, crops or derived images leave the owner's machine or enter
the repo; only the numbers below do. The scripts and outputs are scratch work, not committed.

**Method:**
- Ran Flexdrum's two detectors at level 50 on the linear scans (a throwaway binary linking
  `flexdrum-imaging`).
- Took Auto's connected components as candidates (10,775 in total).
- Per candidate, measured the following in true density (the 3F's gamma 2 removed), against a
  ring of background around it:
  - excess density summed per channel, as R/G and B/G ratios, compared with the file's median
    candidate (the "silver color");
  - the R and B centroid shift from G;
  - per-channel size (radius of gyration);
  - peak excess over the grain;
  - darkest raw value.
- Labeled 336 candidates by eye on downscaled positive crops: per file, the 24 strongest and 24
  at random. Result: 26 clear dust specks or fibers, 23 frame or film edges, 247 picture detail
  or grain, and 40 left out as unsure. Labels are one reviewer's judgment on small crops.

**Results:**

| Measurement | Result |
|---|---|
| Channel registration (phase correlation, central 1024 px) | R and B within 0.06 px of G on all seven files |
| Grain neutrality (high-pass, flat areas) | Luminance grain sd 0.040 to 0.065 D; chroma (R-G, B-G) sd 0.012 to 0.019 D; channel correlation 0.95 to 0.97 |
| Silver color line (R-G and B-G vs density) | Slopes -0.026 to +0.013 per unit D, residual sd 0.004 to 0.008 D: very neutral. The IR-film frames run slightly less dense in blue (slope -0.018 to -0.026) |
| Auto marks at level 50 | 0.09 to 1.3 % of pixels (Classic: 0.40 to 0.83 %), against 0.07 to 0.08 % on the owner's color negative |
| What Auto's 168 strongest candidates were | 21 dust or fiber, 15 frame or film edges, about 120 picture detail (window highlights, foliage and water texture) or grain clumps |
| Chroma deviation from the file's silver color (max of R, B) | Dust median 0.058, detail median 0.030; AUC 0.69 (B alone 0.74). Only 5 of 26 dust exceed the detail's 95th percentile |
| Direction of the dust chroma | Mostly more density in blue than the silver (up to +0.15 of the excess): dust is slightly yellowish in transmission |
| Centroid shift R or B vs G | Dust 0.19 to 0.22 px median, detail 0.17 to 0.21 px; AUC 0.54 to 0.57: no signal |
| Per-channel size difference | Dust 0.9 to 1.1 %, detail 0.4 to 0.6 %; AUC 0.64 to 0.72, but too small to use alone |
| Peak excess over grain (a luminance cue) | AUC 0.75 |
| Darkest raw value (opacity) | Reversed: picture highlights were denser than dust (AUC 0.31). Dust reached D 0.8 to 2.1, never the noise floor |
| Leave-one-out logistic regression | Luminance cues: AUC 0.84, 103 of 247 details wrongly kept at 90 % dust recall. With RGB cues: AUC 0.88, 81 of 247. RGB cues alone: AUC 0.68 |

**What this says:**
- On silver B&W, dust does carry a small color signature: it is slightly warmer than the silver.
  The signature separates dust from picture detail only weakly. Adding the RGB cues to the
  luminance cues cut false positives at 90 % recall by about a fifth (103 to 81). That is real
  but modest, below the one-third bar set in the roadmap experiment.
- The geometric cues (a focal-plane or chromatic-aberration shift) showed nothing at 3200 dpi.
  The 848's channels are registered to a few hundredths of a pixel, and particle edges move no
  more than picture edges.
- Opacity, rated strong for negatives in section 3, fails at this resolution on these films:
  specks are not black. Scattered light and the scanner's blur fill them in, and dense picture
  highlights on a B&W negative reach the same densities. The cue table is corrected below.
- The larger finding: on silver B&W at level 50, Auto over-marks badly. It marks 0.1 to 1.3 % of
  the frame, mostly grain clumps and picture highlights, and it marks frame edges. Candidate
  scoring (recommendation 1) and ignoring the frame border matter more on B&W than any color cue.
- **Caveats:**
  - one scanner and two film types;
  - 26 dust examples;
  - labels from one reviewer;
  - candidates come only from Auto, so dust Auto missed is not counted;
  - 3200 dpi only (the chromatic cue might appear at 6000 dpi and up).

## 7. Hardware and capture tricks without IR (brief)

- **Diffuse vs collimated light:** diffuse light hides base scratches and small dust, because
  scattered light still reaches the sensor. Collimated light makes them, and silver grain,
  stronger. The X5's light condenser is Hasselblad's version of this ([H1], [F1]). Not
  switchable on the 848 as far as known.
- **Multi-pass on the same mount does not help dust:** the dust stays put; averaging only lowers
  noise ([multi-pass](../roadmap/multi-pass-and-oversampling.md)).
- **Rescan after reseating or blowing the film:** dust that moved between two scans is dust;
  the picture does not move. That would be a strong cue, but it needs sub-pixel registration
  between two mountings and the user's time, so it fits only valuable frames. **Inferred**;
  needs hardware.
- **Wet mounting** (a fluid that matches the base's refractive index fills base scratches) is
  not possible on a Flextight: the film is bent without glass.
- **Focus:** the Flextight focuses on the emulsion. Base-side dust is slightly soft, which hurts
  the edge cue and may feed the chromatic cue in 6.4.
- **Prevention:** an anti-static brush and blower before scanning remove more dust than any
  algorithm.
- **Camera scanning with a separate IR or dark-field exposure** works for dye films (and
  dark-field for silver) but is outside Flexdrum's hardware. Importing such masks would be a
  file-format feature, not a detector.

## 8. Existing tools

| Tool | Non-IR method | Auto? | Notes | License |
|---|---|---|---|---|
| FlexColor (848) | Local k-sigma test, run fill, grain median | Yes | Ported exactly in `repair.rs` | Proprietary |
| SilverFast SRDx | Undisclosed; Detection and Tile size controls; aimed at B&W and Kodachrome [S1] | Yes, with manual masking | Vendor claims no softening; users tune per film [S2] | Commercial |
| VueScan | Infrared clean only, shown only with an IR lamp and color film [V1] | Only with IR | The current Filter tab has no other dust option; it also offers grain reduction | Commercial |
| Negative Lab Pro | None found; relies on Lightroom healing | No | **Unverified** (no docs found) | Commercial |
| Lightroom / Camera Raw Dust Removal | AI detection of sensor dust [AD1] | Yes | Not meant for scans [AD2] | Commercial |
| Photoshop Dust & Scratches | Median with threshold | Whole image | Softens detail; ranked above SD and BVMR in [I2] | Commercial |
| Photoshop Content-Aware Fill / Heal | PatchMatch-family fill [PM1] | Manual selection | Good fill quality | Commercial |
| Topaz Photo Dust & Scratch | AI model [T1] | Yes | Local (Apple Silicon, 16 GB) or cloud; can remove detail | Commercial |
| darktable retouch | Manual heal, clone, fill, blur per wavelet scale [D1] | No | Good manual tools | GPL-3.0 |
| RawTherapee spot removal | Manual healing spots (`rtengine/spot.cc`) | No | | GPL-3.0 |
| OpenCV `inpaint` | Telea, Navier-Stokes fills | Fill only | Fast, blurry | Apache-2.0 |
| LaMa | Learned fill given a mask [LA1] | Fill only | Best fill in [I2] | Apache-2.0 (code and weights; training data terms unverified) |
| Bringing Old Photos Back to Life | Learned scratch detector and restoration [B1] | Yes | Poor on film scans per [I2] | MIT |
| FilmDamageSimulator | Synthetic film damage for training and tests [I2] | n/a | Useful as test data | MIT |

## 9. Technique comparison

| Technique | Needs IR? | Works on silver B&W? | Quality | Cost at 100+ Mpx | License |
|---|---|---|---|---|---|
| Digital ICE / iSRD (IR attenuation map) | Yes | No | Very good on dye films | Extra scan pass | Patented (early ones expired); proprietary |
| Dark-field second scan | No (visible or IR) | Yes in principle | Good | Extra pass, special optics | Patent expired [P2] |
| FlexColor local test + run fill | No | Yes | Good specks, smears larger | Fast | Port of proprietary behavior |
| DoG/top-hat candidates + physical cue score (proposed) | No | Yes | Better precision on stars and highlights | Fast, linear, parallel | Own code (GPL-3.0) |
| Per-candidate classifier trained on user brush edits (proposed) | No | Yes | Improves per user and stock | Milliseconds per candidate | Own code |
| Whole-image U-Net segmentation | No | Yes | IoU 0.26 at best [I2] | GPU-heavy, tiles | MIT (simulator); weights to train |
| Neutrality test | No | Weak (image is neutral too) | Strong on color | Free | Own code |
| RGB cues on B&W (6.4, 6.5) | No | That is the point | Weak alone (AUC 0.68); a fifth fewer false positives combined | Cheap | Own code |
| Telea / coherence transport fill | No | Yes | Clean, no grain | Very fast | Apache-2.0 (OpenCV) or own |
| Grain-aware two-layer fill (proposed) | No | Yes | Clean with grain | Fast | Own code |
| PatchMatch / exemplar fill | No | Yes | Good texture, can copy wrong content | Moderate, local windows | Own code (algorithm published) |
| LaMa with mask | No | Yes | Best measured [I2] | GPU or slow CPU; crops only | Apache-2.0 |
| Diffusion inpainting | No | Yes | Inventive, unreliable | Minutes per patch | Varies |

## 10. What applies to Flexdrum

- **No IR, ever, on Flextight hardware.** Build on the visible-light detectors. IR-plane import
  from other scanners' files stays out of scope unless users ask.
- **Keep FlexColor's detector exactly as it is** (parity and golden tests).
- **Grow Auto into "candidates plus score":** keep its DoG candidates and scratch filter, and add
  edge sharpness, flat interior, opacity (only for large specks), shape, and the lighter colored
  scratch detector for color negatives. Score each candidate and threshold the score with Level.
  Ignore the frame and film edges (frame detection already finds them): on the B&W pilot they
  were 15 of Auto's 168 strongest candidates.
- **Use #111's brush edits** as training labels for a small per-candidate classifier, stored
  with the user's settings, off by default until it measurably helps.
- **Replace the run fill for wider components** with the grain-aware two-layer fill. It plugs
  into `repair::Patch` (#107), which already repairs the whole scan once and patches bands, so a
  per-component fill fits without changing banded export.
- **Optional LaMa** for components above a size threshold, behind a setting, run locally on
  crops (ONNX or Core ML; runtime choice open).
- **B&W:** add the silver-color deviation as one term of the score, once a larger labeled set
  confirms the pilot (section 6.5). Do not build a separate RGB detector for B&W.

## 11. Not verified

- Whether the 848 has a light condenser or diffuser like the X5's.
- That FlexColor's dust tool is the retail "FlexTouch".
- SilverFast SRDx's algorithm (undisclosed), and its settings (user reports only).
- Negative Lab Pro having no dust tool (absence of evidence only).
- Lightroom Dust Removal running locally or in the cloud.
- LaMa weight size and training-data license terms; MAT's license (GitHub reports no standard
  license).
- The pilot labels in section 6.5 (one reviewer, small crops, 26 dust examples).
- The physical cue strengths in sections 3 and 6.4 not measured in 6.5, the lighter-scratch behavior of emulsion
  scratches, and the Callier effect statement; all **inferred** or secondary until measured.
- The Wikipedia statements on silver, chromogenic and Kodachrome film; they are uncited there,
  but consistent with the ICE patent's dye-transparency argument.

## Sources

- [H1] Hasselblad, "Flextight X1 and Flextight X5" brochure (sensor, cold cathode lamp, light
  condensator, dust removal per model):
  https://archive.org/download/manualsonline-id-c7cb0db7-8fd0-40fa-964f-416621260cc9/c7cb0db7-8fd0-40fa-964f-416621260cc9.pdf
- [F1] filmscanner.info, Hasselblad Flextight X5 review (secondary):
  https://www.filmscanner.info/en/HasselbladFlextightX5.html
- [A1] Adorama, Flextight 949 listing (secondary): https://www.adorama.com/imaf949.html
- [P1] A. D. Edgar, "System and method for image recovery", US 5,266,805 (IBM, 1993):
  https://patents.google.com/patent/US5266805A/en
- [P2] D. J. Stavely et al., "Film scanner with dust and scratch correction by use of dark-field
  illumination", US 5,969,372 (HP, 1999): https://patents.google.com/patent/US5969372A/en
- [W1] Wikipedia, "Infrared cleaning" (secondary, partly uncited):
  https://en.wikipedia.org/wiki/Infrared_cleaning
- [U1] UniquePhoto community Q&A on IR channel dust detection (forum, secondary):
  https://www.uniquephoto.com/community/qa/how-can-i-use-the-infrared-scan-channel-to-automatically-detect-dust-and-scratches-on-film-scans
- [I1] D. Ivanova, J. Siebert, J. Williamson, "Perceptual Loss based Approach for Analogue Film
  Restoration", VISAPP 2022: https://www.scitepress.org/Papers/2022/108293/108293.pdf
- [I2] D. Ivanova, J. Williamson, P. Henderson, "Simulating analogue film damage to analyse and
  improve artefact restoration on high-resolution scans", Computer Graphics Forum 42(2), 2023,
  https://doi.org/10.1111/cgf.14749, arXiv https://arxiv.org/abs/2302.10004; code
  https://github.com/daniela997/FilmDamageSimulator; data
  https://doi.org/10.6084/m9.figshare.21803304 and https://doi.org/10.6084/m9.figshare.21815844
- [B1] Z. Wan et al., "Bringing Old Photos Back to Life", CVPR 2020:
  https://github.com/microsoft/Bringing-Old-Photos-Back-to-Life
- [LA1] R. Suvorov et al., "Resolution-robust Large Mask Inpainting with Fourier Convolutions"
  (LaMa), WACV 2022: https://arxiv.org/abs/2109.07161, https://github.com/advimman/lama
- [RP1] A. Lugmayr et al., "RePaint: Inpainting using Denoising Diffusion Probabilistic Models",
  CVPR 2022: https://arxiv.org/abs/2201.09865
- [BE1] M. Bertalmio et al., "Image inpainting", SIGGRAPH 2000:
  https://doi.org/10.1145/344779.344972
- [TE1] A. Telea, "An Image Inpainting Technique Based on the Fast Marching Method", Journal of
  Graphics Tools 9(1), 2004: https://doi.org/10.1080/10867651.2004.10487596
- [BM1] F. Bornemann, T. März, "Fast Image Inpainting Based on Coherence Transport", J. Math.
  Imaging and Vision 28, 2007: https://doi.org/10.1007/s10851-007-0017-6
- [CR1] A. Criminisi, P. Pérez, K. Toyama, "Region Filling and Object Removal by Exemplar-Based
  Image Inpainting", IEEE TIP 13(9), 2004: https://doi.org/10.1109/TIP.2004.833105
- [PM1] C. Barnes et al., "PatchMatch: A Randomized Correspondence Algorithm for Structural Image
  Editing", ACM TOG 28(3), 2009: https://doi.org/10.1145/1531326.1531330
- [G1] R. Garnett et al., "A universal noise removal algorithm with an impulse detector", IEEE TIP
  14(11), 2005: https://doi.org/10.1109/TIP.2005.857261
- [L1] T. Lindeberg, "Feature Detection with Automatic Scale Selection", IJCV 30, 1998:
  https://doi.org/10.1023/A:1008045108935
- [J1] L. Joyeux, O. Buisson, B. Besserer, "Detection and removal of line scratches in motion
  picture films", CVPR 1999: https://doi.org/10.1109/CVPR.1999.786991
- [K1] A. Kokaram, "On Missing Data Treatment for Degraded Video and Film Archives: A Survey and a
  New Bayesian Approach", IEEE TIP 13(3), 2004: https://doi.org/10.1109/TIP.2004.823815
- [S1] Imaging Resource, "New SilverFast release provides dust & scratch removal without
  infrared": https://www.imaging-resource.com/articles/new-silverfast-release-provides-dust-scratch-removal-w-o-infrared
- [S2] S. Schlüter, "The battle with dust & scratches 2.0" (user report):
  https://www.sebastian-schlueter.com/blog/2017/1/23/the-battle-with-dust-scratches-20
- [V1] Hamrick, VueScan manual, Filter tab: https://www.hamrick.com/vuescan/html/vuesc31.htm
- [AD1] Adobe, "Remove sensor dust in a photo" (Lightroom Classic):
  https://helpx.adobe.com/lightroom-classic/desktop/process-and-develop-photos/distraction-removal-dust.html
- [AD2] Adobe Community, "Distraction Removal: Dust (Camera Raw and Lightroom Classic)" thread
  (staff note on scanned negatives):
  https://community.adobe.com/t5/lightroom-classic-discussions/distraction-removal-dust-camera-raw-and-lightroom-classic/m-p/15409946
- [T1] Topaz Labs, Topaz Photo "Dust & Scratch": https://docs.topazlabs.com/topaz-photo/dust-and-scratch
- [D1] darktable user manual, retouch module:
  https://docs.darktable.org/usermanual/stable/en/module-reference/processing-modules/retouch/
- RawTherapee source, spot removal: https://github.com/Beep6581/RawTherapee/blob/dev/rtengine/spot.cc
