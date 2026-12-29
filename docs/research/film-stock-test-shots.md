# Film stock test shots

How to shoot, develop, scan and measure test rolls, so that Flexdrum can ship a starting point for
each color negative stock. Written 2026-12-23. No test roll has been shot yet: numbers marked
"estimate" are worked out from the code and from datasheets, not measured.

Issue: [#578](https://github.com/narrowstacks/flexdrum/issues/578) (film stock profiles).
[#275](https://github.com/narrowstacks/flexdrum/issues/275) lets a stock choose its setup.
Background: [modern-negative-engines.md](../roadmap/modern-negative-engines.md).

## In short

1. Photograph a ColorChecker on each stock at six exposures, from 2 stops under to 3 over, plus an
   unexposed frame and a few real pictures. That is 12 frames, one 6x6 roll of 120.
2. Have all the rolls developed together, C-41, with no push or pull.
3. Scan every frame on the same scanner with the same holder, resolution and white level, and a
   new calibration for each scan.
4. Measure each stock's gray line, contrast and color mixing, and compare the result with the
   automatic fit on pictures that were not used for the measurement.

Start with two or three stocks. If a measured stock does not clearly beat the automatic fit, stop
there: more rolls will not change the answer.

## What the test has to find out

The Print and Flat engines already measure each picture: the film base from the rebate, then the
density range of each channel. What they cannot see in one picture, they assume. A test roll
replaces these assumptions with measurements:

| What | Today, for every stock | Where | What the test gives |
|---|---|---|---|
| Gray line slopes: how fast red and blue density rise against green | 0.90 and 1.15, give or take 0.09 and 0.06 | `SLOPE`, `gray_axis.rs` | The stock's own slopes, and whether the line is straight at both ends |
| Color mixing between the dyes (crosstalk) | One assumed table, at 70 % | `DYE_MIX`, `negative.rs` | A table fitted to the chart's color patches |
| Print contrast | A hand-picked value for some stocks, else 1.0 | `contrast`, `data/stocks.toml` | A value based on the film's measured contrast |
| Film gamma, for linear output | 0.6 | `FILM_GAMMA`, `negative.rs` | The slope of each channel's curve |

Different slopes are what turn shadows green while highlights turn pink. No single white balance
can fix that, which is why the exposure series matters more than the number of colors on the chart.

A stock's setup must not store the film base, density ranges, exposure or white balance. Those
change with the roll, the lab, the light and the picture, so Flexdrum keeps measuring them.

## What you need

- **A ColorChecker Classic, 24 patches.** Read the production date on the back. The colors changed
  in November 2014, and X-Rite publishes [separate reference
  files](https://www.xrite.com/service-support/new_color_specifications_for_colorchecker_sg_and_classic_charts)
  for charts made before and after. Do not use a faded or dirty chart. A small chart works if each
  patch is at least 1 mm wide on the film.
- **One roll of each stock**, in date and stored alike. Write down the emulsion number and expiry
  date from the box. A second roll of one stock, from another batch if possible, shows how much
  rolls differ.
- **A camera with full manual control**, one lens for all the rolls, a tripod and a cable release.
  Interchangeable film backs save time, because the chart and camera can stay in place.
- **A light meter**, incident if you have one, or a gray card.
- **Something matte black**, larger than the chart, to put behind it. It keeps stray light down.
- **Steady light**: clear sun around midday, or two flashes on manual power, one at 45° on each side.
- **A neutral density filter**, 2 or 3 stops, if you shoot fast film in the sun (see the table
  [below](#exposure-settings)).
- **A notebook** or phone for the log.

A separate gray step scale is not needed. The chart's six gray patches cover almost 5 stops, and
the exposure series moves them over almost 10 stops in total. The same film exposure also comes up
several times, from different patches in different frames, which shows up a shutter speed that is off.

## Shot list

For one roll of 6x6 (12 frames):

| Frame | Subject | Exposure |
|---|---|---|
| 1 | Nothing: lens cap on, fastest shutter speed, smallest aperture | None |
| 2 | ColorChecker | -2 |
| 3 | ColorChecker | -1 |
| 4 | ColorChecker | 0 (box speed) |
| 5 | ColorChecker | +1 |
| 6 | ColorChecker | +2 |
| 7 | ColorChecker | +3 |
| 8 | ColorChecker, same settings as frame 4 | 0 |
| 9 | A face, in the same light | 0 |
| 10 | The same face | +1 |
| 11 | A scene with sky, green plants and something neutral gray or white | 0 |
| 12 | The same scene | +1 |

Frame 1 records the film base over a large area, as a check on the rebate around the other frames.
Frame 8 shows whether the light changed during the series. Frames 9 to 12 are for judging the
result only. Do not use them to fit anything.

**Why -2 to +3.** Kodak gives [Gold 200](https://www.kodakprofessional.com/sites/default/files/wysiwyg/pro/resources/E7022%20Gold%20tech%20sheet.pdf)
that same latitude, and the 848 sets the upper limit. Its reading of one pixel is mostly noise past
about D 2.74. On a typical masked film, the white patch at +3 reaches about D 2.8 in blue
(estimate). Averaging a whole patch still gives a useful number there, but +4 would mostly measure
the scanner.

**Other formats**

- **6x7 (10 frames):** leave out frames 10 and 12.
- **6x4.5 (15 or 16 frames):** add the chart at 0 in open shade and at 0 under warm indoor light.
  They show whether the stock's slopes hold in other light.
- **35 mm (36 frames):** shoot the 6x4.5 list twice. The second set shows how well the
  measurement repeats.

## Exposure settings

Change only the shutter speed in sun, so the lens draws every frame the same way. Change only the
aperture with flash, because the shutter speed does not control flash exposure and the power
setting can change the flash's color.

In direct sun at f/22, the series needs about these speeds. They come from the exposure tables in
Kodak's datasheets. Your meter decides the real value for frame 4.

| Box speed | -2 | 0 | +3 | |
|---|---|---|---|---|
| ISO 100 | 1/125 | 1/30 | 1/4 | |
| ISO 200 | 1/250 | 1/60 | 1/8 | |
| ISO 400 | 1/500 | 1/125 | 1/15 | At the limit of a leaf shutter |
| ISO 800 | 1/1000 | 1/250 | 1/30 | Needs a filter with a leaf shutter |

- If the lens stops at f/16, every speed is one step faster, so ISO 400 needs a filter too.
- If you use a neutral density filter for one stock, use it for all of them. Filters are rarely
  perfectly neutral, and this way every stock gets the same tint.
- Stay at 1 second or shorter. Kodak's datasheets for [Portra
  400](https://www.freestylephoto.com/static/pdf/product_pdf/kodak/e4050_Kodak_Portra_400.pdf),
  [Ektar 100](https://www.kodakprofessional.com/sites/default/files/2025-07/e4046.pdf) and Gold 200
  ask for no correction from 1/10,000 to 1 second. Check the datasheet of any other stock.
- Avoid the shutter's fastest speed when you can. On mechanical shutters it is often the least
  accurate.
- With flash, f/22 for -2, f/11 for 0 and f/4 for +3 covers the series. Set the power so that f/11
  is correct.

## On the day

1. If the film was in the refrigerator, let it warm up in its sealed package. Kodak gives 45
   minutes for a 120 roll and 75 minutes for 35 mm from 2 °C.
2. Put the chart upright in front of the black background, facing the light. Keep colored walls,
   grass and clothes away from it.
3. Point the camera straight at the chart. Make the chart fill about the middle half of the frame:
   the light is most even there. With an 80 mm lens on 6x6 and a full-size chart, the distance is
   about 0.9 m.
4. Look for glare from the camera position. If the black patch looks gray, turn the chart or move
   the light.
5. Meter at the center and at the four corners of the chart. They must agree within 0.1 stop, or a
   third if that is the finest your meter shows.
6. Meter once for box speed, set the camera to manual, and shoot the list. Do not meter again
   between chart frames.
7. Write down the frame number, aperture, shutter speed and time of every frame.
8. Load the next stock and repeat. In sun, shoot all the rolls within about an hour. Stop if a
   cloud passes, and shoot that frame again if you have one to spare.

Ask the person in the portraits whether the picture may be used for testing. The repository is
public, so test scans never go into it.

## Developing

- Send all the rolls to one lab, together, as soon as you can. Kodak asks for processing as soon
  as possible after exposure.
- Ask for normal C-41, with no push, pull or cross-processing, and for the rolls to run in the same
  batch if the lab can do that.
- You do not need lab scans or prints.
- Write down the lab and the date.

If you develop at home, do all the rolls in one tank and one fresh kit. Those results describe your
own process, so do not ship them as the stock's defaults without a lab-developed roll to compare.

## Scanning

The scanner sets its exposure and gain on open light, not on the film. Two scans made with the same
settings can therefore be compared directly, however dense the frame is.

**Keep these the same for every frame of every roll**

| Setting | Value | Why |
|---|---|---|
| Scanner | One unit | Lamp, filters and sensor differ between units |
| Software | One Flexdrum version | FlexColor files lack the record of white level and calibration |
| Holder | 6x6, one frame at a time (`60x60`) | It fixes the optics, and leaves some rebate in the scan |
| Resolution | 1600 dpi | Half the 848's native 3200 dpi in this holder. A 4 mm patch is 250 pixels wide, and a file is about 100 MB |
| White level | The default (1.0624) | The app always uses it. Open light clips, but the base of a masked color film does not |
| Calibration | New for every scan | A reused calibration may let the black level drift (inferred, not measured), which matters most in dense frames |
| File | Flexdrum 3F | It keeps the unprocessed data and the scan's settings |

These do not matter, because they are stored next to the data and do not change it: film type,
conversion engine, Auto, setups, curves, sharpening and dust removal.

**Steps**

1. Clean the film and the holder. Let the scanner warm up for about 30 minutes (a cautious guess:
   the warm-up drift of the 848's lamp has not been measured).
2. In the app, turn on **Settings > Scan > Every scan** under Calibration. With `flexctl`, each
   command calibrates by itself.
3. Scan the unexposed frame first. Scan all the others, then scan the unexposed frame again. The
   two must agree within 0.02 D (a starting value). If they do not, let the scanner warm up longer and start again.
4. Scan the whole holder opening, not a crop, so that some rebate shows.
5. Do all the rolls in one session if you can. A roll is about 1.3 GB.

With `flexctl`, one frame is:

```sh
flexctl scan --frame 60x60 --dpi 1600 --film negative --engine print -o P400-a-04.fff
```

Name the files `STOCK-ROLL-FRAME`, then put the log in the scans, so that a file still says what it
is after it moves. `flexctl roll stocks` lists the stock names.

```sh
flexctl roll set P400-a-04.fff --roll-id P400-a --label P400-a --stock "Portra 400" \
  --lab "Lab name" --developed 2027-01-15 --frame 4 --aperture 22 --shutter 1/125 --caption "chart 0"
```

For a whole roll it is quicker to write a CSV once and use `flexctl roll apply` (see
[cli.md](../cli.md#roll)). Check one file with `flexctl inspect`: it must show 1600 dpi, white target
17406 and "calibration measured for this scan".

These commands ran on the simulator on 2026-12-23. Nobody has done this session on a real scanner
yet.

**What to hand over:** one folder per roll with its 13 scans, the shooting log, the chart's
production date, and the emulsion number, expiry date and lab of each roll.

## Checks before measuring

Leave a frame out, or scan it again, when one of these fails:

- Frames 4 and 8 differ by more than 0.03 D on the gray patches: the light changed.
- The unexposed frame and the rebate of the other frames differ by more than 0.05 D: fog or a light
  leak.
- The gray patches of all the frames do not fall on one smooth curve per channel: a shutter speed
  or aperture is off. If only one frame is off, move it along the exposure axis until it fits, and
  note the correction.
- A patch has dust, a scratch or glare. Use the median of the patch, not the mean, and look at it.

The limits are starting values. Replace them once the first rolls show the real spread.

## Measuring

Flexdrum has no tool that reads a ColorChecker scan yet. The densitometer in the app reads single
patches, which is enough to check one roll by hand. For more, write a small tool that reuses the
target sampling in `it8.rs`. That reads the middle 60 % of each patch, but takes the mean; use the
median here, so that dust does not count.

1. **Read the patches.** For all 24 patches in frames 2 to 8, take each channel's density over the
   film base.
2. **Use one density scale.** The densitometer subtracts the scanner's pedestal of 35 and compares
   with open light (17406). The engines compare with full scale (16383) and leave the pedestal in.
   In thin areas the two nearly agree. At D 2.77 on the densitometer, the engines see about D 2.40.
   Values that go into an engine must be measured on the engine's scale (`DensityScale::full_scale`).
3. **Draw the curves.** Plot the density of the gray patches against exposure in stops, per
   channel. Exposure is the patch's reflectance from the chart's reference file times the frame's
   exposure. The slope of the straight part is the film's gamma. Trust the black patch least: stray
   light in the camera lifts it.
4. **Fit the gray line.** Plot red and blue against green for the same patches. The slopes are the
   stock's values for `SLOPE`. Look at both ends: if the points bend away from the line, the stock
   needs a curve there and not only two slopes.
5. **Fit the color mixing.** With the grays held neutral, find the crosstalk table that brings the 18
   color patches of frame 4 closest to the target. Check it on frames 3, 5 and 6.
6. **Set the contrast** last, on the chart at 0, since the first three change how it looks.

Two limits to remember:

- The slopes describe the stock **as this 848 sees it**. Published curves use a lab densitometer's
  filters (Status M), so they are a useful check but cannot replace the measurement. Whether one
  unit's numbers suit another 848, or another model, is not known.
- The chart's reference colors are not a perfect target. Film is not meant to copy colors exactly,
  and a table that forces it to would remove the look people choose the stock for. Aim for neutral
  grays and correct hues, and leave saturation and contrast to the stock. Agree on this target
  before fitting.

## Does it beat the automatic fit?

Render frames 9 to 12 and the chart frames twice, with the automatic fit and with the stock's
values, and compare:

- **Grays:** the average tint (CIE a\*b\* distance from neutral) of the gray patches, over all the
  exposures.
- **Consistency:** how much the same patch changes color from -2 to +3.
- **Pictures:** the face and the scene side by side, judged without knowing which is which.

Then do the same on a roll that was **not** used for the fit. A stock profile is worth shipping when
it lowers the gray tint there by more than two rolls of that stock differ from each other, and nobody
prefers the automatic version of the pictures. If a stock's slopes fall inside the spread the
automatic fit already allows (0.81 to 0.99 for red, 1.09 to 1.21 for blue), expect a small gain.

## Getting the result into Flexdrum

- **Works today:** `contrast` and `engine` per stock in `crates/flexdrum-imaging/data/stocks.toml`.
  You can try values without a build in your own `stocks.toml` in the config folder.
- **Planned:** a stock that names a setup ([#275](https://github.com/narrowstacks/flexdrum/issues/275)).
- **Not possible yet:** slopes and a crosstalk table per stock. Both are constants for all film
  today, so they need new fields on the stock and a way to pass them to the fit
  ([#578](https://github.com/narrowstacks/flexdrum/issues/578)).

With each shipped value, record how many rolls it came from, their emulsion numbers, the lab, the
scanner and the Flexdrum version. Ship only numbers measured this way. The film data used for the
gray line score is CC BY-SA and stays out of the repository.

## Other kinds of film

- **Black and white:** there are no color layers to compare, so shoot only the gray part. The
  developer and time change the contrast more than the stock does, so a result holds for one stock
  in one developer.
- **Slide film:** use an IT8 target and `flexctl build-profile` instead
  ([custom-input-profile.md](../roadmap/custom-input-profile.md)).
