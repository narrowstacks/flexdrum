# Modern negative engines

Status: done-partly (follow-ups listed) | Size: L | Group: Image processing and color
Depends on: icc-color-management (working space), highlight-headroom-calibration (unclipped base)

Implemented (2026-12-05), on top of the density engine in `negative.rs`:

- Film base from the rebate (`crates/flexdrum-imaging/src/rebate.rs`): frame detection runs on
  the linear image (at most 1000 px), and the film outside the turned pictures (grown 0.4 %),
  unclipped, not open light and under D 2.5, is sampled: the clearest 3 %, then the median of
  what lies within 0.15 summed D of it. Rejected (falls back to the 99.9th percentile over the
  whole image) when under 0.2 % of the image, when that band is under a fifth of the outside
  film, or when over 1 % of the picture is clearer than it. The density ranges are then fitted on
  the pictures only (inset 3 %), which keeps the holder mask and open light out of them.
  `develop::fit_with` with `FitHints` (film size, holder picture size, or a cached sample) does
  this; `develop::fit` without hints behaves as before apart from the crosstalk default. The
  setting records `BaseFromRebate`.
- Roll fit (`roll.rs`, `NegativeParams::analyze_regions`): one base and range fit over several
  regions, each weighing the same (strided to the smallest one's size). The base is the median of
  the rebate samples found, else estimated over all the film. A preview on which detection finds
  two or more pictures is fitted this way automatically and gets a roll id. Scans do not carry
  an automatic roll (#319): a batch scan sharing the preview's look lands with the film base
  and ranges of its own pixels and the look's adjustments, and once the batch is over its saved
  frames share one roll fit over their own scans (`finish::batch_roll`, `workspace/batch_roll.rs`)
  and are saved again; a batch of one keeps its own fit, and Settings > Scanning "Fit each scan
  on its own" keeps every frame's. "Fit roll" in the Negative section fits over a preview's
  crops, or over the marked scans, and marks the roll explicit (`Explicit` in `Roll`); scans of
  a preview with an explicit roll follow it as they are. Stored in the
  `FlexdrumEngine` key only (`Roll`: id, frame count, base, ranges, follow), so the FlexColor
  flavor drops it with the rest of the engine choice. Each frame keeps its own adjustments; "Use
  roll fit" off fits the frame alone over the roll's base, on restores the roll's ranges.
- Staying on the roll (2026-12-25): Auto on a scan of a roll gives it its own fit over the roll's
  base and turns "Use roll fit" off, so one click goes back (`develop::auto_correct_frame`). A
  conversion switch puts the frame back on its roll (`develop::rejoin_roll`); the FlexColor
  conversion has no roll, so the window remembers it until the picture closes. The roll's ranges
  stay as fitted for the first output: a Print fit clips 0.5 % and Flat's own 0.1 %, so a frame
  switched to Flat can clip a little more until Fit roll runs again. With one scan marked, Fit
  roll takes the open scans of the same catalog roll, or of the same fit, that did not opt out.
- Gray line (2026-12-22, `gray_axis.rs`, `NegativeParams::level_grays`): a color negative's red
  and blue ranges follow the line the film's grays lie on, instead of each channel's own thinnest
  and densest areas. Those two ends used to become gray whatever they showed, so a blue sky or a
  brown shadow tinted every gray in between. With the base removed, grays lie near
  `d_red = o + s * d_green` (and so for blue); the film sets the slopes, nearly the same for all
  stocks, and the light the offsets. The fit weighs likely films and lights, the picture's
  brightest area and the pixels near the line. Print keeps green's range, and so its
  brightness; its strongest colors can reach full scale in one channel, as on paper. Flat's
  ranges only grow along the line until they take in the old ones, so it clips no more than
  before and can come out a little flatter. Color negatives only, single frames and rolls (a
  roll fit takes the frames of the selected scan's film type); stored settings do not change
  until they are fitted again. A stored balance made over the old kind of ranges is converted
  then (`GrayLine` marks the new kind), so that a cast is not taken out twice.
  It is converted at the middle of the new kind, which is in the picture: fits up to 0.1.2 could
  take in the holder, and their middle was then past every pixel. A frame on a roll whose base is
  an estimate is fitted over its own rebate when it shows, then moved to the roll's base.
  - **The score.** 24 photographs (the Kodak PhotoCD test set), each on 5 of 11 color negative
    films under daylight, shade, 4000 K or 3000 K light, 120 frames: spectra through each film's
    published sensitivities, curves and dyes, then a guess of the 848's lamp and filters. The
    target is the same negative printed on Kodak Endura with its gray patch neutral. The film
    data is Andrea Volpato's [spektrafilm](https://github.com/andreavolpato/spektrafilm)
    (profiles CC BY-SA 4.0), read by a separate small model; none of it is in this repository.
  - **Results** with `flexctl negative` before and after, CIE a*b* distance, lower is better:
    tint of known grays 13.5 to 9.9 on average and 24.6 to 16.4 for the worst tenth of the
    frames; color of the whole picture 14.5 to 12.3. The gray tint is lower on 68 % of the frames
    and more than 3 higher on 8 % (mostly pictures with few grays). Knowing the grays exactly
    would give about 1, so most of what is left is guessing the light from one picture.
  - The owner's 848 scan (the 6x7 above): white walls in the shade went from b* 20 to 13, and the
    owner's own correction of the same frame has 7. FlexColor's stored preview has 31, a strong
    yellow green cast, so it is no target for color.
  - Limits: the lamp and filters are assumed, one real scan was checked, and the tuning and the
    score use the same photographs (each half alone picked the same values).
- Stretch limit (2026-12-30, `NegativeParams::limit_stretch`): Print treats a color negative's green
  density range under 0.9 as 0.9, widened about its middle, with red and blue widened by the same
  factor. Before, a flat negative was stretched all the way from black to white, which made its
  contrast and its colors too strong. Single frames and rolls, new fits only; Flat, B&W and
  ranges of 0.9 or more do not change. On a 6x4.5 frame from the Flextight Photo (range 0.67),
  pixels with a clipped channel went from 5.1 % to 1.6 % in the highlights and from 3.1 % to
  0.0 % in the shadows. The value was set on that frame and one 35 mm frame (0.75).
- White balance picker: "Pick neutral" under the balance sliders; the next click in the viewer
  averages 1 % of the image's shorter side on the full-resolution linear data and solves the
  red and blue offsets with the densitometer's neutral-gray solver
  (`NegativeParams::neutral_balance`, shared through `Workspace::neutralize`), one undo step.
- Temperature and tint (2026-12-16): `white_balance.rs` reads and sets the balance as a light's
  color temperature in kelvin and its tint (Duv from the blackbody locus, Krystek's
  approximation in `cie.rs`, 100 tint units = Duv 0.033). The correction is the reference
  light (5500 K, daylight film) over the given light in linear sRGB, one gain per channel,
  turned into each engine's balance units (`NegativeParams::balance_log_gains`, the slide
  engine's `10^-balance`). Green keeps its offset, so brightness stays. No new stored value:
  Temperature, Tint and the Red, Green and Blue sliders are views of the same balance and move
  together (the balance sliders now reach plus or minus 0.5 so that 2500 K fits). A fit reads
  5500 K whatever the light was, because each channel's range is fitted: the numbers are a
  correction from the fit.
- Saturation for Print and Flat negatives (2026-12-16): a matrix on the normalized densities,
  each channel moved about a gray weighted 1:2:1, composed after the crosstalk matrix in the
  same render path (rows sum to 1, neutrals stay neutral). Stored as `Saturation` only when it
  is not 1. The same slider drives the slide engine's existing saturation.
- Crosstalk correction: a 3x3 matrix on the normalized densities (each channel's place in its
  range, after balance), from an assumed dye overlap table (`DYE_MIX`, inferred from typical dye
  curves, not measured), inverted and scaled so every row sums to 1: balanced neutrals stay
  exactly neutral and only colors move. Strength 0 to 200 % in the collapsed Negative section;
  new color negative fits start at 100 %, B&W at 0, settings saved before default to 0 (unchanged
  look). Rendering uses per-channel place tables, the matrix and an interpolated curve table
  (the plain lookup path stays when strength is 0).
- `flexctl negative FILE... --out-dir DIR [--wb x,y] [--crosstalk S] [--flat]` writes JPEGs of
  each fit (plain, rebate, crosstalk, roll with several files, picked balance) and prints the
  fitted values.
- Tests: rebate sampling on a synthetic strip with open light and holder mask, rejection when
  only picture surrounds the box, detection plus sampling on a strip; roll fit rendering one scene
  exposure alike on a dark and a bright frame (and not with per-frame fits), joining and leaving a
  roll; crosstalk matrix rows sum to 1, neutral scene unchanged by crosstalk while a colored patch
  gains separation; the picker solving a known cast with crosstalk on; old settings without the
  new keys load. `tests/negative_real.rs` (gated on `FLEXDRUM_REAL_3F`) and
  `tests/ui/negative-engines.txt` (picker, crosstalk slider and reset, roll fit over detected
  crops, scans carrying the roll, opting out and back in).
- Real scan check (the owner's 6x7 color negative, 3200 dpi, thin rebate on two sides): the
  rebate base was found (0.451, 0.187, 0.106 against the percentile's 0.461, 0.191, 0.110), so
  the base changes little on this file; it matters most on previews with open light around the
  film. Crosstalk at 100 % gives visibly richer browns, blue denim and warmer skin than the plain
  Print fit; skin leans slightly ruddy, so 100 % may be a touch strong; new color negative fits
  therefore start at 70 % (owner's choice, 2026-12-05). The picker made the
  clicked patch exactly neutral (247, 247, 247); on this sunlit scene that cooled the picture,
  as expected of balancing on a warm-lit white. Roll consistency is only checked synthetically
  and on the simulator: the owner's set had one frame.

## Follow-ups

- Contrast and saturation: on the score above the Print render has about 1.2 times the print's
  color strength, because each frame is stretched to full range and paper is not. The stretch
  limit above handles flat scenes; the score was not run again with it.

- Parametric paper curve (toe, shoulder, gamma per channel) and the film-stock profile table:
  not started; profiles need a color chart shot on each stock. How to shoot, scan and
  measure the test rolls: [film-stock-test-shots.md](../research/film-stock-test-shots.md).
- Measure the crosstalk matrix (a chart on film, or the stock's published dye curves) instead of
  the assumed `DYE_MIX`; tune the default strength on a roll of the owner's scans.
- The linear DNG positive (`dng.rs`) does not apply crosstalk yet.
- A roll report.
- The densitometer's film base could use `rebate::sample` too (its own follow-up).
- Acceptance (8 of 10 frames of a roll need no tweaking) is unmeasured: needs a full roll.

## Goal

Offer negative conversions that beat FlexColor's classic curves on color and tonality, next to
the classic engine, with per-film behavior and a simple, non-destructive control set.

## Background

- FlexColor inverts with a gamma curve plus a fixed color-negative shaping curve per FilmType
  (`docs/re/image-pipeline.md` §I.4.2, §I.4.3) on gamma-2.0 data, then levels and color
  correction. Results depend heavily on presets per film.
- Done: `crates/flexdrum-imaging/src/negative.rs`, a density-domain engine: film base division,
  log density, per-channel range fit ignoring the rebate, `Flat` and `Print { contrast }` outputs,
  exposure and density-offset white balance. Selected per setting through `FlexdrumEngine`
  (`document.rs`) and `EngineKind` (`workflow.rs`).
- References (ideas only, no code copied): Negative Lab Pro (Lightroom plugin, closed source;
  known for per-film/scanner profiles, "roll analysis" sharing settings across a roll, tone
  profiles and white balance pickers); negpy (open source, check its license before reading code
  closely); darktable negadoctor (GPL, documented method: Dmin, D max, print paper model).

## Implementation ideas

- Film base from the rebate: use auto-frame-detection's gap regions to sample base per strip
  instead of the 99.9th percentile (`analyze` already accepts `base`).
- Roll analysis: fit density ranges over all frames of a strip or session (union of
  percentiles), then apply the same parameters to every frame so a roll is consistent. Store the
  roll id in Flexdrum metadata.
- White balance picker: click a neutral area in the preview; solve density offsets.
- Per-channel curve model: replace the single S curve with a parametric paper model (toe,
  shoulder, gamma per channel) like negadoctor's, plus a "film profile" table of defaults for
  common stocks (Portra, Ektar, Gold, Fuji 400H, CineStill) measured from the owner's scans.
- Crosstalk correction: a 3x3 matrix in density space to undo dye overlap (the biggest color gain
  over per-channel inversion; inferred from how negadoctor and NLP describe their models).
- B&W: single-channel or channel-averaged density (see small-ideas) with the same curve model.
- Engines are pluggable through `pipeline::Engine`; keep the classic engine untouched.

## Open questions and risks

- Profiles per stock need a reference (a color chart shot on each film); without it, defaults
  are educated guesses. Start with neutral defaults and roll analysis.
- Avoid UI sprawl: a handful of controls (Exposure, Contrast, Warmth/Tint, Black/White points)
  plus advanced per-channel controls in a collapsed section.

## How to test

- Unit: existing synthetic negative tests (`neutral_scene_comes_out_neutral_and_ordered`) plus
  roll analysis consistency and the WB picker solving a known cast.
- Real scans: side-by-side renders (classic vs modern) of the owner's negatives in a contact sheet
  generated by `flexctl render --engine ... --sheet`.
- Offscreen UI: switch engines, `expect engine=` in `state` (as `tests/ui/review-fixes.txt` does).

## Acceptance criteria

- On the owner's color negatives, the modern Print engine gives neutral grays and pleasing skin
  tones without per-frame tweaking for at least 8 of 10 frames from a roll.
- Switching engines is instant on the preview and never changes the raw data.
