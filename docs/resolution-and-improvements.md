# Flextight 848: where resolution comes from, and what we can improve

Status: analysis from the decompile only. Nothing here has run on hardware yet.
Sources: `docs/re/scan-flow.md` §5, `docs/re/scanner-lifecycle.md`, `_kModelProperties` row 5 and
`_kStdFrameTable` (dumped into `crates/flextight/src/frames.rs`).

## How the 848 makes pixels

- The sensor is one trilinear CCD line, **7992 pixels at 9 µm**, the same pitch across the whole line.
  There is no denser region in the middle: every column is a full RGB sample.
- Horizontal (across the film) resolution is set by **optics**. A zoom lens (optic motor) and a moving
  CCD (CCD motor) image the frame width onto the 7992 pixels:
  `TakeOneDpi = 7992 × 2.54 / frame_width_cm`.
- Vertical (along the film) resolution is set by **how far the drum turns per line**, sent in SET WINDOW
  as `dpi × 10000`. It is not tied to the sensor at all.
- A "take" (1, 2, 3, 4) bins N CCD pixels and steps the drum N times coarser: `dpi = TakeOneDpi / N`.
  Take 1 is the only mode that uses every sensor pixel.
- Model limits for the 848: optical dpi **950 to 8000** (`_kModelProperties[5]`, floats 950.0 and 8000.0).

Native take-1 resolution of the standard holders (width for scanner mode 1):

| Holder | Width used | Native dpi | Pixels across |
|---|---|---|---|
| 24x36 HiRes | 2.537 cm | 8000 | 7992 |
| 24x36 | 3.222 cm | 6300 | 7992 |
| 45x60 | 5.075 cm | 4000 | 7992 |
| 60x60 ... 60x170 | 6.344 cm | 3200 | 7992 |
| 90x120 | 8.458 cm | 2400 | 7992 |
| 4"x5" | 9.95 cm | 2040 | 7992 |

## Can we unlock max dpi across the full width?

**Not in a single pass.** Any one scan line has at most 7992 pixels, so `dpi × width_cm / 2.54 ≤ 7992`.
Reaching 8000 dpi across a 6 cm frame would need about 19,000 pixels per line, which needs lateral
stitching. The 848 has no lateral axis: the drum turns (vertical), and both motors move along the optical
axis (zoom and focus). Nothing can move the field of view sideways.

What FlexColor itself shows (`MoveCropForTrueResolution` 0x399978, `FrameWidthForTrueResolution`
0x3998ba): when it zooms in, the narrower field of view stays **centered on the optical axis**, and the crop
is shifted to compensate. So "more pixels in the center" is true in a practical sense: only a region
centered across the holder can be zoomed into.

## Improvements we can make

1. **Crop-aware optical zoom by default.** FlexColor zooms to the crop only in "true resolution" mode
   (resize level 3). Otherwise it scans the whole frame width and upsamples the crop in software. We can
   zoom the optics to the crop width whenever the crop is horizontally centered, up to 8000 dpi. Example:
   a 3 cm wide center crop of a 6x6 gets about 6770 true optical dpi instead of 3200 dpi plus
   interpolation. The UI should show the centered zoom window and the true dpi live.
2. **Never upsample silently.** FlexColor hides 15 to 60 % spline upsampling (resize levels 1 and 2).
   We output native optical pixels and report the real dpi. Any resizing becomes an explicit export option.
3. **Keep highlights in raw output.** The 848's white-calibration target (17406 on a 16383 scale) maps
   open film base to about 106 % and clips. For the raw/linear output we can calibrate to a target below
   full scale and keep the headroom.
4. **14-bit linear raw output.** FlexColor stores gamma-2.0 data and corrects destructively. We keep the
   calibrated linear 14-bit data (DNG or linear TIFF) and edit non-destructively.
5. **Multi-pass averaging and multi-exposure (HDR).** Integration time is a SET WINDOW field, so we can
   scan the same frame at several exposures, or several times, and merge them. That cuts noise in dense
   shadows (slides). This needs hardware tests for drum registration between passes.
6. **Vertical oversampling.** The drum step is independent of the sensor. FlexColor already oversamples
   vertically N times when the drum would otherwise move too fast (`StartScanLimitDrumVelocity`). We can
   expose that for noise averaging along the film.
7. **Beyond 8000 dpi (experimental, risky).** The 8000 limit is a table value, but the focus model is
   fitted to factory focus points and the motors have physical end stops. The firmware also rejects
   unsupported settings (sense 0x900/0x902). Probing past 8000 is only worth trying once basic scanning
   works, behind an explicit "experimental" switch, and never writing to scanner flash.
