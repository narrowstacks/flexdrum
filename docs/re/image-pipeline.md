# FlexColor 4.8.13 image correction pipeline (Flextight scanner path)

This document reverse-engineers how FlexColor turns raw 14-bit scanner data into final RGB, CMYK, gray or
line-art output. Part I covers the tonal and color stages (curves, levels, negative inversion, ColorCorr,
saturation, lightness, output modes). Part II covers the filters (USM, color noise, dust and grain repair)
and color management. Every claim is tagged **confirmed** (read from the decompile or binary) or
**inferred**, with function addresses from `re/FlexColor.i386`. For the file container, see `3f-format.md`.

## Overview: per-line order of operations

Source: `CLineCorrection::Correct` 0x328430 and `CImageData::DoScan` 0x2f3330 (**confirmed**; details in I.2 and II.1).

1. Raw scanner line, 14-bit (0..16383). When the source is a 3F file, the stored 16-bit samples are shifted right by 2 (see `3f-format.md`).
2. Film repair (dust/scratch/grain) attached to the scanner/reader stage (II.4).
3. EnhancedShadow `DarkColorFilter` (positives only) (I.4.8).
4. Three 16384-entry per-channel tone LUTs: GammaNeg, then Highlight/Shadow/DotColor/EndPoints wrapping Gamma, Gradations, negative curves, Contrast/Brightness, Gray point, then a slope limiter (I.4).
5. `ColorMap14bit`: ColorCorr 6x6 plus Saturation (I.5.1).
6. `ApplyYGrad`: Lightness (I.5.3).
7. Mirror, then `CSharpenAndBlur::Sharpen`: luminance USM and optional color noise filter (II.2).
8. Line handler: ICC conversion (ColorSync) and Mode-specific bit-depth packing (I.6, II.5).

Camera-only classes that share names (CXMLLut, CColorCorrection, CFilmCurve, CGradation, CHistogramStretch,
CRGBNoiseReduction, CNoiseInterface, RawDeNoiser, CLabUSM) are not used on the scanner path. **confirmed** by caller checks (I.5.2, II.3).


# Part I: Tonal and color stages


Scope: scanner (Flextight) path only. Camera-back classes are noted where they share names but are not
part of the scanner pipeline. Every claim is tagged **confirmed** (read directly from the decompile or the
binary) or **inferred** (reasoned from code plus data, not proven). Addresses are Ghidra/nm function
addresses in `re/FlexColor.i386` (they match `nm` exactly; file offset = vmaddr - 0x1000 for both __TEXT
and __DATA in this dump).

Conventions used below:

- "14-bit" means the internal working range 0..16383 (0x3FFF). All per-pixel math runs on interleaved
  `uint16` RGB triples in this range. **confirmed** (every LUT is 0x4000 entries, every clamp is 0x3FFF).
- `eColorType` index: 0 = master/gray, 1 = R, 2 = G, 3 = B, 4 = C, 5 = M, 6 = Y (7 = presumably K).
  **confirmed** for 0..6 by the color-correction UI string `"RGBCMY"` mapped to indices 1..6
  (TColorCorrWindow::NewValue 0x868fe, UpdateFromCorr 0x86f74) and by Highlight/Shadow/Gray arrays being
  `[master,R,G,B]`.
- Curve objects expose `Get14From14(x)` (vtable +0x34), `Get8From8` (+0x2c), `ReCalculate14` (+0x38),
  `ReCalculate8` (+0x3c), `SetActive` (+0x44). **confirmed** (CCurve 0x2b5268, CAggregateCurve 0x2b813a).
  An inactive curve is the identity. **confirmed** (CCurve::Calculate14Bit 0x2b5268).

## I.1. Setting keys to internal fields

From `CImageCorrection::DecodePartFrom` 0x2eacc2 and `DecodeFrom` 0x2eb38e. **confirmed**

| Key | Field | Type / range as stored | Notes |
|---|---|---|---|
| Contrast | +0x1f2 | int8 | slider; used by CContrastCurve |
| Brightness | +0x8d | int8 | used by CContrastCurve |
| Lightness | +0x354 | int16 | only values > 0 have any effect (see 5.3) |
| ApplySliders | +0x5e8 | bool, default true if key absent | gates Contrast/Brightness curve and Lightness |
| Gradations | +0x28..+0x40 | 7 x CPointCurve | [0]=master, [1..3]=R,G,B, [4..6]=C,M,Y |
| Threshold | +0x5c0 | uint16, 0..255 | line-art threshold |
| ApplyCurves | +0x5e9 | bool, default true | gates all 7 gradation curves |
| FilmCurve | +0x60c | int, default 4 | camera only (CCameraPixelCorrection) |
| Shadow | +0x5b6 | uint16[4] 14-bit | [master,R,G,B] |
| Gray | +0x22a | uint16[4], 8-bit values 0..255 | [master,R,G,B]; master unused by math |
| Highlight | +0x232 | uint16[4] 14-bit | [master,R,G,B] |
| Gamma | +0x220 | float | 2.0 = identity, see 4.1 |
| DotColor | +0x1f3 | uint8[14] | [0..6] shadow dot for eColorType 1..7, [7..13] highlight dot |
| EndPoints | +0x204 | int[2], default [1,1] | [shadow mode, highlight mode], see 4.6 |
| ApplyHistogram | +0x5ea | bool, default true | gates Gamma curve, Highlight/Shadow mapping, neutral gray curve |
| ColorCorr | +0x1a8 | int16[36] | 6x6 matrix, see 5.1 |
| Saturation | +0x1f0 | int16 | see 5.1 |
| GradationSliders | +0x224 | int8[3] | **dead in 4.8.13**: its curves at +0x44.. are never allocated (SetGradationSlider 0x2e9f62 null-checks; PrepareGradations 0x2e92c2 never creates them) **confirmed** |
| ApplyCC | +0x88 | bool, default true | gates ColorCorr+Saturation |
| ColorModel | +0x608 | int | camera only |
| USMAmount/DarkLimit/Radius/NoiseLimit/ColFactor, ApplyUSM | +0x5c2/+0x5ca/+0x5ce/+0x5cc/+0x5c4[3], +0x89 | | sharpening (other section) |
| NoiseFilterBias, DustLevel, ApplyDust | +0x610, +0x5e4, +0x8a | | dust/noise (other section) |
| ColorNoiseRadius, ApplyCNFilter | +0x5ec, +0x5f0 | | other section |
| EnhancedShadow | +0x20c | bool | see 4.2 and 4.7 |
| LensCorrection, VignetteAmount, ColorTemperature, Tint, EV | +0x614, +0x618, +0x5f4, +0x5f8, +0x600 | | camera only |
| Mode | +0x358 | int | output mode, see 6 |
| Convert | +0x5d0 | bool | internal name `kKeyUseColorSync` (string "Convert" set in `_global.c`) **confirmed** |
| SoftProof, EmbedProfile | +0x5be, +0x5d1 | bool | |
| InputProfile/RGBProfile/CMYKProfile/GrayProfile | +0x23c/+0x384/+0x90/+0x49c | CFileSpec | |
| FilmType | +0x210 | int | 0 = positive, 1 = color negative, 2 = B&W negative |
| AutoShadow, AutoHighlight | +0x8c, +0x8b | int8 | see 3 |
| RemoveCastShadow, RemoveCastHighlight | +0x35d, +0x35c | bool | see 3 |

FilmType meaning: **confirmed** from the code paths (0 skips all negative curves, 1 enables CNegativeCurve,
1 and 2 enable CGammaNegCurve) and **confirmed** against shipped settings (`Standard Negative/B&W negative
standard.xml` has FilmType 2, Mode 2; `Negative RGB standard.xml` has FilmType 1; all `Standard/*` have
FilmType 0).

Defaults when a setting is reset (`ResetCorrection` 0x2eca88, `ResetSetup` 0x2ec924, `SetDefaultHSGValues`
0x2e9fb0): Gray = 128, Highlight = 16383, Shadow = 0 if scanner type (+0x5b4) == 1 else 1024, Gamma = 2.2
if scanner type == 1 else 2.0, DotColor = 0 (shadow) / 255 (highlight), EndPoints = [1,1], ColorCorr = 0,
Saturation = 0, Threshold = 128, USM 0/10/10/0, ColFactor 100. **confirmed**. The shipped Flextight
settings instead use Highlight 14400 / Shadow 960 / Gamma 2.0 for positives. **confirmed** (Settings XML).

Shipped value ranges seen in `Resources/Settings/**/*.xml` (123 files): Contrast 0/10/20, Saturation
0/7/10/15/25, Lightness 0/15, Gamma 2/2.2, Mode 0/2/4, FilmType 0/1/2, USMAmount -60/0/100/250, USMRadius
10/25, AutoHighlight/AutoShadow 0, Gradations always 0..255 control points. **confirmed**

## I.2. Top-level order of operations (scanner)

The per-line driver is `CLineCorrection::Correct` 0x328430; buffers are interleaved 14-bit RGB.
**confirmed**

1. Pre-correction: `CPixelCorrection` if present (camera), else `CImageData::PreCorrect` 0x2ed348, which is
   a plain copy when no pixel corrector is attached (scanner case). **confirmed** for the code;
   **inferred** that scanner images have no pixel corrector.
2. `CImageCorrection::DarkColorFilter` 0x2ec024 (called via vtable +0x20; vtable read from the binary at
   0x6098e8 confirms slot 0x20 = DarkColorFilter). Float argument = scanner dark-noise std dev
   (`CScanner*::GetDarkStdDev`, scanner vtable +0x30, as used in `CImageData::PerformCorrection`
   0x2ed72c). **confirmed**
3. Per-channel final tone LUT: `out[c] = LUT_c[in[c]]`, three tables of 16384 uint16 built by
   `CalculateFinalGradations` 0x2ea38c (section 4). **confirmed**
4. `ColorMap14bit` 0x2ec4fe: selective color correction + saturation (section 5.1). **confirmed**
5. `ApplyYGrad` 0x2e8b1c: Lightness (section 5.3). **confirmed**
6. Mirror, then `CSharpenAndBlur::Sharpen` (USM, other section). **confirmed**
7. Line handler chosen by Mode does the color-managed conversion and bit-depth packing (section 6).
   **confirmed**

Before a scan or correction run, `CImageData::PrepareCorrections` 0x2f0744 calls, in order:
`CalcNeutralCurves` (gray balance), `CalculateFinalGradations` (LUTs), `PrepareColorMap` (CC
coefficients). **confirmed**

`CImageData::PerformCorrection` 0x2ed72c is a variant used for stream-to-stream correction: steps 1-4 then
color conversion in place (RGBToRGB, or RGBToGray+GrayToRGB for Mode 2/5), writing 14-bit; it skips
Lightness, mirroring and sharpening. **confirmed**

The 8-bit preview path (`Calculate8bitGradations` 0x2ec29a) evaluates the same curve graph through the
`Get8From8` methods with 256-entry tables. **confirmed**

## I.3. Highlight/Shadow auto levels (scanner)

Histogram source: `CImageData::CalcHistogram` 0x2f5efc. In "input" mode the preview pixels (after
`PreCorrectVignetting`) are passed through the per-channel `CGammaNegCurve` buffer (identity for
positives) and binned at `value >> 6` into 256 bins per channel (`CHistogram`, 256 x uint32). So
Highlight/Shadow live in the post-negative-inversion 14-bit domain. **confirmed**

`CHistogram::AreaIndex(fromShadow, pct)` 0x2e47f6: `f = max(0, pct/100)`; if `pct == 0`, `f = 0.008`.
`limit = f * total_count`. Walk bins from 0 upward (shadow) or 255 downward (highlight), accumulating
counts while `cumulative <= limit`; return the bin where it stops. `ShadowIndex`/`HighlightIndex`
0x2e491a/0x2e48f4 call it with AutoShadow/AutoHighlight. `CImageData::HistogramAuto` 0x2edb8a stores
`index << 6`. **confirmed**. (So AutoShadow/AutoHighlight 0 means 0.8% clip, N > 0 means N% clip;
the UI unit is **inferred** to be whole percent.)

`CImageData::CalculateAutoDensity(bool histogram)` 0x2f67fe:

- histogram = true: per-channel lo/hi from HistogramAuto; histogram = false: from the selected area
  (`SpotRGBDensity`). **confirmed**
- If RemoveCastShadow is false: all three shadows = min(R,G,B shadow). If RemoveCastHighlight is false:
  all three highlights = max(R,G,B highlight). **confirmed**
- Offset step, per channel with `range = hi - lo`: `lo += AutoShadow * range / 100` (clamped >= 0) and
  `hi -= AutoHighlight * range / 100` (clamped <= 16383). In histogram mode each offset is applied only if
  that value is <= -2 (positive values were already used as clip percentages). In area mode always.
  **confirmed**
- Writes Shadow14/Highlight14 for eColorType 1..3 only; master [0] untouched. **confirmed**

`CImageCorrection::SetAutoLevels` 0x2ec358 / `AddStandardGamma` 0x2ebeac (sqrt for positives, `(1-x)^5`
for negatives, applied to 14-bit levels) are only called from `CCaptureFlow` (camera). **confirmed**.
**inferred**: this means scanner data is already in a gamma-2-like encoding that camera linear data is
square-rooted into.

`CHistogramStretch` (used only by CMultiShot), `CStatHistogram` (used by CFilmDetector auto-frame
detection) are not part of the scanner tone pipeline. **confirmed** (callers via grep).

## I.4. Per-channel tone LUT

### I.4.0 Graph built by `PrepareGradations` 0x2e92c2 and evaluated by `CalculateFinalGradations` 0x2ea38c

For each c in {R=1, G=2, B=3} (i = c-1). **confirmed**

```
A_c = Aggregate[ Gamma            (op 0)
                 Grad[0] master   (op 0)
                 NegCurve(158.7, 100.6)  master  (op 0)
                 NegCurve_c        (op 0)   R:(107.5,145.1) G:(139.9,124.5) B:(146.7,90.4)
                 Grad[c]   RGB    (op 1)
                 Grad[c+3] CMY    (op 2)
                 Contrast/Brightness (op 0)
                 NeutralPoint_c (CSinglePointCurve)  (op 0) ]
HS_c  = CHighShadowCurve(c, inner = A_c)
LUT_c = Aggregate[ GammaNeg_c (op 0), HS_c (op 0) ]  sampled at x = 0..16383
```

`CAggregateCurve::Get14From14` 0x2b813a semantics: keeps `acc` (running value) and `in` (last composed
value). op 0: `acc = f(acc); in = acc`. op 1: `acc += f(in)` (no clamp). op 2:
`acc = clamp(acc - f(in), 0, 16383)`. **confirmed**. So with t = the value after the negative curves:
`acc = t + Grad[c](t) - Grad[c+3](t)` (identity curves cancel). Max 30 sub-curves. **confirmed**

After sampling, a slope limiter runs: for i = 0..16382, `if LUT[i+1] > LUT[i] + 64 then LUT[i+1] =
LUT[i] + 64`. **confirmed** (0x2ea38c). LUT storage: 3 x 0x8000 bytes at +0x214. **confirmed**

Enable gates (`EnableCurves` 0x2e8c38): the 7 gradations follow ApplyCurves, Contrast follows ApplySliders,
Gamma follows ApplyHistogram, NeutralPoint_c follows `ApplyHistogram && !flag(+0x5eb)`. GammaNeg_c is
forced active. Negative curves are never gated by flags (only by FilmType). **confirmed**

All curve buffers: CBufferedCurve caches 256 x uint8 and 16384 x uint16 tables. **confirmed**
(0x2b5104, 0x2b5140)

### I.4.1 CGammaCurve (Gamma key) 0x2b53e8

`d = Gamma - 1; if d < 1 then d = 1 - 0.8 * (1 - d)`;
`y = trunc( (x/16383)^(1/d) * 16383 )`. 8-bit: same with 255. **confirmed**
Gamma 2.0 gives d = 1, the identity. Gamma 2.2 gives `x^(1/1.2)`. Gamma 1.8 gives d = 0.84.

### I.4.2 CGammaNegCurve (negative inversion) 0x2b8cc8

Identity if inactive or FilmType == 0. Otherwise (FilmType 1 or 2):
`D = EnhancedShadow ? 17700 : 16383` (8-bit: 275.5 : 255); `p = 0.2`;
`y = trunc( (1 - (x/D)^2)^(1/p) * 16383 )`, that is `(1 - (x/D)^2)^5`. **confirmed**
Debug overrides `NegVarGamma` (p, accepted in 0.099..10.1) and `StretchNegGamma` (multiplies D, accepted in
1.01..1.11) exist but are off by default. **confirmed**

### I.4.3 CNegativeCurve (color-negative shaping) 0x2b8f78

Active only when FilmType == 1 (and debug key `NoNegCurve` absent). Parameters (a, b) are in 8-bit units;
14-bit uses `A = 64a, B = 64b`. Two parabolas joined at (A,B) with slope 1 at the join: **confirmed**

- x < A: `y = ((A-B)/A^2) * x^2 + x * (1 - (2A - 2B)/A)`; result <= 0 or >= 16384 stores 0.
- x >= A: `u = x - A; y = ((16383-B) - (16383-A))/(16383-A)^2 * u^2 + u + B`; out of (0,16384)
  stores 0x4000 (a bug: 16384, not 16383).

Passes through (0,0), (A,B), (16383,16383). Master (158.7,100.6); R (107.5,145.1); G (139.9,124.5);
B (146.7,90.4). **confirmed**

### I.4.4 CPointCurve (Gradations, CCurvePoint X/Y/DY) 0x2b964a / 0x2b9378

- Up to 10 control points, X and Y are uint8 (0..255), kept sorted by X; inserting an existing X fails.
  DY is decoded as an integer into a double (`CCurvePoint::DecodeFrom` 0xaf702) and is not used by the
  evaluator. **confirmed**
- Default curve: (0,0),(255,255). **confirmed** (SetDefault 0x2b8752)
- If n < 3, or every point has X == Y: piecewise-linear between consecutive points; 14-bit uses `X<<6`,
  `Y<<6` except 255 maps to 16383. Entries below the first point are not written. **confirmed**
- Otherwise: a single Bezier curve of degree n-1 over all points. The code is a Cox-de Boor B-spline of
  order n with knot vector `[0]*n + [1]*n` (`ComputeIntervals` 0x2b72da, `Blend` 0x2b78d6), which is the
  Bernstein basis. **confirmed**. Sampling: t = j/255 (8-bit) or j/16383 (14-bit) for j = 1..254 or
  1..16382; each point `P(t) = sum_i scale*P_i * B_i(t)` with per-term truncation to int16 (scale 1 or 64),
  clamped to [0, scale*256-1] (`ComputePoint` 0x2b7afa). Consecutive samples are joined by integer linear
  interpolation into the table; the walk starts from (0,0) (the t=0 sample is ignored) and ends with a
  straight segment from the last sample to (255,255) / (16383,16383) regardless of the last control
  point. **confirmed**
- `SolvePoly`/`Poly` (quadratic/cubic fit) have no callers. **confirmed** (grep)

### I.4.5 CContrastCurve (Contrast + Brightness keys) 0x2b56e4

`c = 2*Contrast/50`, `b = Brightness/50`. **confirmed**

- x < 8192: `k = (b > 0) ? x/8192 : 1`; `y = x + k*b*8192 + (x-8192)*c*x/16384`
- x >= 8192: `k = (b <= 0) ? (16383-x)/8192 : 1`; `y = x + k*b*8192 + (x-8192)*c*(16384-x)/16384`
- clamp to [0,16383], truncate.

(Constants 1.220703125e-4 = 1/8192, 6.103515625e-5 = 1/16384.) `CContrastBrightnessCurve` (linear
gain/offset) and `CThresholdCurve` are never instantiated by the pipeline. **confirmed** (grep: only their
own files).

### I.4.6 CHighShadowCurve (Highlight, Shadow, DotColor, EndPoints) 0x2b5a48, setup 0x2b6912

For channel c: `S = Shadow14[c]`, `H = Highlight14[c]`, `Dlo = DotColor[c-1]*16383/255`,
`Dhi = DotColor[7+c-1]*16383/255`. If ApplyHistogram is false: S=0, H=16383, Dlo=0, Dhi=16383, modes 0.
**confirmed**

- x < S: shadow mode 0: Dlo; 1: `x*Dlo/S`; 2: 0.
- S <= x < H: `y = Dlo + A_c( trunc((x-S) * 16383/(H-S)) ) * (Dhi-Dlo)/16383`.
- x >= H: highlight mode 0: Dhi; 1: `Dhi + (x-H)*(16383-Dhi)/(16384-H)`; 2: 16383.

So Highlight/Shadow are a per-channel linear stretch applied before the whole inner curve graph A_c, in
the post-GammaNeg domain. **confirmed**

### I.4.7 Neutral gray point (Gray key) `CalcNeutralCurves` 0x2e967e + CSinglePointCurve 0x2b6c70

`m = (Gray[R] + Gray[G] + Gray[B]) / 3` (8-bit). For each channel the CSinglePointCurve point is set to
`(Gray[c], m)` (8-bit units, x64 in 14-bit). **confirmed**. If (Convert or EmbedProfile) and Gray != (128,128,128)
and FilmType == 0 and a color manager exists, the target is adjusted: (m,m,m)*64 is pushed through the
color manager (vtable +0x10, RGBToRGB) and each channel's target becomes
`m - ((out_c - in_c) - mean(out - in)) / 64`, canceling the output profile's gray cast.
**confirmed** for the arithmetic, **inferred** for the purpose.

CSinglePointCurve formula (same parabola pair as 4.3 with `A = 64*x0, B = 64*y0`); values outside
(0,16384) become 0 below the point and 0x3FFF above it. **confirmed**

### I.4.8 EnhancedShadow, `DarkColorFilter` 0x2ec024

Active only if EnhancedShadow and FilmType == 0 (for negatives EnhancedShadow instead changes D in 4.2).
**confirmed**. `p = min(darkStdDev, 10)`, `n = sqrt(p)*3 + 10`. Per channel `s_c = Shadow14[c]^2/16383`;
`ms = mean(s)`; `t1 = ms + n`, `t2 = ms + 4n`. For each pixel: `avg = (R+G+B)/3`,
`dev = sum_c (v_c - s_c)`. Weight `w = 0` if avg < t1, `w = (avg-t1)/(t2-t1)` if t1 <= avg < t2, no change
otherwise. If w < 1: `v_c = clamp(s_c + (1-w)*(dev/3) + (v_c - s_c)*w, 0, 16383)`. This desaturates
near-black pixels toward a neutral offset. **confirmed** (runs on raw input, before the LUT).

`FinalNoiseLimit` 0x2ebd5a uses the same `s_c` plus `4n`, pushed through LUT_c and ApplyYGrad, to report
per-channel output noise floors (consumer: sharpening). **confirmed**

## I.5. Color stages after the LUT

### I.5.1 ColorCorr and Saturation: `PrepareColorMap` 0x2e9098, `ColorMap14bit` 0x2ec4fe

`ColorCorr[k]`, k = (row-1)*6 + (col-1), row and col in eColorType 1..6 = R,G,B,C,M,Y.
Row = the hue region being edited, col = the color added. **confirmed** (Set/GetColorCorrection 0x2ea148
/ 0x2e8de0 index `(row*6+col)*2 + 0x19a`, base 0x1a8).

Per pixel (r,g,b) six hue weights: **confirmed**

```
wR = max(0, r - max(g,b))   wG = max(0, g - max(r,b))   wB = max(0, b - max(r,g))
wC = max(0, min(g,b) - r)   wM = max(0, min(r,b) - g)   wY = max(0, min(r,g) - b)
```

Coefficients, with `cc(row,col)` and S = Saturation:

```
r' = r - [ wR*(cc(R,G)+cc(R,B)+cc(R,C))     + wG*(cc(G,G)+cc(G,B)+cc(G,C)+S)
         + wB*(cc(B,G)+cc(B,B)+cc(B,C)+S)   + wC*(cc(C,G)+cc(C,B)+cc(C,C)+S)
         + wM*(cc(M,G)+cc(M,B)+cc(M,C))     + wY*(cc(Y,G)+cc(Y,B)+cc(Y,C)) ] / 100
g' = g - [ wR*(cc(R,R)+cc(R,B)+cc(R,M)+S)   + wG*(cc(G,R)+cc(G,B)+cc(G,M))
         + wB*(cc(B,R)+cc(B,B)+cc(B,M)+S)   + wC*(cc(C,R)+cc(C,B)+cc(C,M))
         + wM*(cc(M,R)+cc(M,B)+cc(M,M)+S)   + wY*(cc(Y,R)+cc(Y,B)+cc(Y,M)) ] / 100
b' = b - [ wR*(cc(R,R)+cc(R,G)+cc(R,Y)+S)   + wG*(cc(G,R)+cc(G,G)+cc(G,Y)+S)
         + wB*(cc(B,R)+cc(B,G)+cc(B,Y))     + wC*(cc(C,R)+cc(C,G)+cc(C,Y))
         + wM*(cc(M,R)+cc(M,G)+cc(M,Y))     + wY*(cc(Y,R)+cc(Y,G)+cc(Y,Y)+S) ] / 100
```

Rule of thumb: a positive column value X removes from the channels that are not X: col R subtracts from
G and B, col C subtracts from R, and so on. Saturation S subtracts `S% * dominance` from the non-dominant
channel(s) of each hue region. Float math, truncated to int16, negatives clamp to 0 and >16383 clamp to
16383. Skipped entirely if ApplyCC is false or every `cc + S` is 0. **confirmed**

The 36-element array and its 6x6 reading are **confirmed**; the UI meaning "row = hue being corrected"
comes from `TColorCorrWindow::NewValue` using `GetCurrentColor()` as the row. **confirmed**

### I.5.2 CColorCorrection / CXMLLut / CFilmCurve / CGradation: camera only

`CColorCorrection` 0x358750 (3x3 matrices, 64K LUTs, `gCameraPreferences`), `CXMLLut` 0x35db30
(Colormaps/*.xml: keys `tf`/`tt` flash and tungsten color temps 5000/2900, `vf`/`vt` 3-vectors,
`mf`/`mfd`/`mt` 3x3 matrices, `CbS/CbE/CrS/CrE` grid bounds, `DivFactor`, `LUTTable{Flash,TS}{Std,Repro}`
Cb/Cr pair tables; values linearly interpolated in color temperature clamped to 2500..9000; matrix temp
clamped <= 8000; `DecryptArray` maps v to `v*0.5+1`), `CFilmCurve`/`CGradation` 0x358356 (FilmCurve key)
are used only by `CRawColorCorrection` and `CRawColorParams` (camera raw). Not needed for Flextight.
**confirmed** (callers via grep). Colormap file names reference 22/31/39 MP backs, Ixpress, Leica.

### I.5.3 Lightness: `SetLightness` 0x2ea2d8, `ApplyYGrad` 0x2e8b1c

Lightness curve (+0x84) is a CPointCurve with points (0,0), (2, 2 + trunc(L*250/100)), (50,50),
(255,255) (the third point comes from debug value `gDebugValue+0x18`, default 50, replacing an initial
(100,100)), so a cubic Bezier. **confirmed**. Applied only if L > 0 and ApplySliders: per pixel
`Y = (333*R + 333*G + 333*B)/1000` (`CColorManager::RGBToY` 0x2a2b8e with factors 0.333 at 0x4f5260),
`delta = curve14(Y) - Y`, then each channel `v = min(v + delta, 16383)`. **confirmed**. Negative
Lightness does nothing; L above about 101 would overflow the uint8 Y control value. **confirmed**

## I.6. Output modes (Mode key) and bit depth

`CLineCorrection` ctor 0x327d1a picks the line handler: **confirmed**

| Mode | Handler | Conversion (CColorManager / CColorSyncManager) | Packing |
|---|---|---|---|
| 0 | CRGBLineHandler 0x2ef958 | RGBToRGB(world 2, ..., 2) | `v >> 6` to 8-bit |
| 1 | CRGB16LineHandler 0x2ef85e | RGBToRGB if enabled | `v << 2` to 16-bit |
| 2 | CGrayLineHandler 0x2ef750 | RGBToGray then GrayToGray | `v >> 6` |
| 3 | CLineArtLineHandler 0x2ef6ec | RGBToGray, bit = 1 if `gray>>6 > Threshold` | 1 bpp, MSB first |
| 4 | CCMYKLineHandler 0x2ef900 | RGBToCMYK (ColorSync) | 8-bit x4 |
| 5 | CGray16LineHandler 0x2ef7da | RGBToGray then GrayToGray | `v << 2` |

`CColorManager::RGBToGray` 0x2a2a34: `gray = trunc(0.2125 R + 0.7154 G + 0.0721 B)`, clamp 16383.
`RGBToLineArt` 0x2a2ab2. **confirmed**. Shipped settings use Mode 0 (RGB), 2 (Gray, B&W negatives) and
4 (CMYK). Gray8/RGB8 truncate (no rounding, no dither). **confirmed**

## I.7. Reimplementation checklist

1. Input: 14-bit RGB from the scan (0..16383).
2. If FilmType 0 and EnhancedShadow: DarkColorFilter with scanner dark std dev.
3. Build LUT_c (c = R,G,B) by sampling
   `HS_c(GammaNeg_c(x))` with `A_c` inside HS_c as in 4.0, then the +64 slope limiter.
4. Apply LUTs, then ColorMap14bit (if ApplyCC), then Lightness (if L > 0 and ApplySliders).
5. Sharpen (other section), then convert/pack by Mode.

Open points (**inferred** or unresolved): the exact Flextight raw encoding feeding step 1 (the Gamma 2.0 =
identity design and the camera-only sqrt in AddStandardGamma suggest gamma-2-encoded scanner data); the UI
units of AutoShadow/AutoHighlight; the role of flag +0x5eb (disables neutral curves, set by
SetNeutralActive callers); scanner type +0x5b4 values.

# Part II: Filters and color management


Scope: sharpening (USM), color noise filter, camera noise reduction (brief), film repair
(dust/scratch/grain), and ColorSync color management. Addresses are FlexColor 4.8.13 i386.
All pixel values below are on the 14-bit working scale 0..16383 (0x3fff) unless stated.

## II.1. Where the filters sit in the per-line pipeline

**confirmed** (CLineCorrection::Correct 0x328430, CImageData::DoScan 0x2f3330). For every
scan line, in this order:

1. Scanner delivers a raw line. If ApplyDust is on, the CFilmRepair filter is attached to the
   scanner (`CScanner::SetFilmRepairFilter`, called from DoScan 0x2f3330 and
   `CImageData::PerformResizing` 0x2ee564) so dust/scratch/grain repair runs on the *raw,
   uncorrected* lines, before any curve.
2. `CImageData::PreCorrect` (or CPixelCorrection for cameras).
3. `CImageCorrection` vtable+0x20 (per-line correction, receives the scanner's dark std dev).
4. Final gradation LUT per channel (`GetFinalGradation(1..3)`, 16384-entry ushort tables).
5. `CImageCorrection::ColorMap14bit` (color correction).
6. `CImageCorrection::ApplyYGrad`.
7. Mirror (if ImageDescription Mirror).
8. `CSharpenAndBlur::Sharpen` (USM and color noise filter, on corrected 14-bit RGB).
9. Line handler (by Mode): ICC conversion and bit-depth reduction (section 5).

So USM and color noise run *after* all tone/color corrections and *before* the ICC output
conversion. **confirmed**

The concrete class on Mac is `CSharpenAndBlurSSE` (created by `CImageDataMac::NewSharpenAndBlur`
0x4512e); it overrides HorizontalSum/VerticalSum (vtable 0x60b5c0, `DeterminateFunctionPtrs`
0x428190), but its wrappers (0x42875e, 0x4286ec) only take the SSE2 path when sigma2 >= 0.01,
that is with the color noise filter on. Luminance-only USM always runs the scalar
`CSharpenAndBlur` integer code. **confirmed**. The SSE2 path packs the taps into 16-bit vectors
and multiplies by a float reciprocal of the sum (`SetupHorizontalCoeffsVectors` 0x428358,
`SetupVerticalCoeffsVectors` 0x428222) instead of dividing, so with the color noise filter its
rounding can differ from the scalar code by a level. **inferred** (the SSE2 sum loops were not
read).

Which scale and source the callers pass (**confirmed**):

- The 5-argument `CLineCorrection` constructor (0x327d1a), used by `CLineHandlerCorrection`, passes
  scale 1.0. `CCaptureFlow::Scan` builds the 3F's corrected preview (IFD1) this way, from the
  resized preview lines, after `SetScannerType(2)`: IFD1 is sharpened at the full-resolution
  radius on the small image, without the +120, and with no line handler, so without ICC.
- The on-screen preview (`CImageConverterOffscreen::ConvertRect` 0x2e810c, via
  `CLineCorrection::Reset`) passes noise 0 and scale `1/DownSizeFactor`.
- The noise argument is the scanner's `GetDarkStdDev` (for a live scan the value stored in the
  3F's 0xB4C7).

## II.2. Unsharp mask and color noise filter (CSharpenAndBlur)

### II.2.1 Setting storage (CImageCorrection)

**confirmed** offsets and defaults (`SetDefaultSharpness` 0x2ea038, `SetDefaultDust`
0x2ea06c, setters 0x2ea596..0x2ea5e2, `DecodePartFrom` 0x2eacc2):

| Plist key | Field | Type | Default |
|---|---|---|---|
| USMAmount | +0x5c2 | short (can be negative) | 0 |
| USMColFactor | +0x5c4..0x5c8 (R,G,B) | ushort[3] | 100,100,100 in all shipped settings |
| USMDarkLimit | +0x5ca | short | 10 |
| USMNoiseLimit | +0x5cc | uchar 0..255 | 0 |
| USMRadius | +0x5ce | short | 10 |
| ApplyUSM | +0x89 | bool | |
| ColorNoiseRadius | +0x5ec | long | 0 |
| ApplyColorNoise (key `ApplyCNFilter`) | +0x5f0 | bool | on when the key is absent |
| FilmType | +0x210 | 0 positive, 1 color negative, 2 B&W negative (from shipped plists) | |

Shipped values (Resources/Settings, **confirmed** by grep): USMAmount in {-60, 0, 100, 250}
(-60 in the negative presets, 250 in "Medium" sharpness), USMRadius 10 (25 in one preset),
USMDarkLimit 10, USMNoiseLimit 0, ColorNoiseRadius 0. UI slider limits live in
Localized.rsrc PPob resources and were not decoded. **inferred**

The Texture window's sliders (`cfil`/`cnoi` in `English.lproj/Localized.rsrc`) limit
ColorNoiseRadius to 0..50, USMRadius to 1..50, USMNoiseLimit and USMDarkLimit to 0..255 and
USMAmount to -200..999. The symbol for the color noise switch's key is `_kKeyApplyColorNoise`, but
its string is `ApplyCNFilter`: that is the key in files. Flexdrum 0.1 wrote `ApplyColorNoise`.
The window enables the color noise controls for cameras only; a scan's settings can still hold
them, and the scanner path renders them. **confirmed**

Note: the Swift model lacks `ApplyColorNoise` and `NoiseFilterBias` (+0x610, camera only).

### II.2.2 Reset: deriving filter parameters (CSharpenAndBlur::Reset 0x3c0d16)

Inputs: `noise` = scanner dark std dev (scanner vtable+0x30 `GetDarkStdDev`; CScannerTIFF
returns a stored float 0x3b6e54, CScannerSCSI returns `3*sqrt(min(d,10))+10` 0x390a72), and
`s` = output scale (1.0 for full-resolution output; smaller for previews). **confirmed**

1. `s`: if s > 1 then s = 1; if s < 0.5 then s = 0.5 - (0.5 - s)*0.5 (= 0.25 + s/2).
2. Luminance sigma: `sigma1 = USMRadius * s / 10`. If s < 1 and sigma1 < 0.5, sigma1 = 0.5.
3. Chroma sigma: `sigma2 = ColorNoiseRadius / 10` only if the original s > 0.8 and
   ApplyColorNoise is set; otherwise 0 (color noise filter off). So the color noise filter is
   skipped in small previews.
4. If ApplyUSM is off: amount A = 0, dark limit D = 640, noise limit N = 0.
   Else: `D = max(USMDarkLimit << 6, mean_c(FinalNoiseLimit_c))`, `A = USMAmount`,
   `N = USMNoiseLimit << 6`.
5. `CImageData::CalcAutoUSM` (0x2f0662) overrides when an auto-USM flag (CImageData+0x68 == 1,
   meaning not identified) is set: sigma1 *= max(0.4, ((dpi*zoom/100 - 1000)*0.5)/1000 + 1),
   A = 120 if FilmType == 1 else 200. **confirmed** code, **inferred** trigger.
   Otherwise, if ScannerType == 1 (live hardware scanner; 2 = reading a 3F/TIFF file, see
   `CImageData::SetScanner` 0x2edada) then **A += 120**. So a live scan with USMAmount -60
   sharpens at 60, while reprocessing the same setting from a 3F file uses -60. **confirmed**
6. Tone table is mirrored (tab[i] swapped with tab[16383-i]) when FilmType == 1. **confirmed**

`CImageCorrection::FinalNoiseLimit` (0x2ebd5a): only for FilmType 0 and when final gradations
exist. Per channel c: `x = Shadow14[c]^2 / 16383 + 4*(3*sqrt(min(noise,10)) + 10)`, clamp to
16383, `y_c = FinalGrad_c[x]`, then the three y_c go through `ApplyYGrad`. Their mean becomes a
lower bound for D: the dark limit is never below the output level of "shadow point plus scanner
noise". Shadow14 is at +0x5b8 (`GetShadow14` 0x2e8ff0). For FilmType != 0 the three values
stay 0 but still go through `ApplyYGrad`, so the floor is the lightness of black (0 unless
Lightness lifts it). x is computed in float: `(float)(S*S/16383) + (sqrt(min(noise,10))*3+10)*4`,
truncated. **confirmed**

### II.2.3 Gaussian kernel (CalcMatrix 0x3c0714, Distribution 0x3c06a8)

`w(x, sigma) = exp(-(x/sigma)^2)` (so sigma is sqrt(2) times the standard deviation); if
sigma == 0 the function uses 0.1, if sigma < 0 it returns 1 (constants 0.1 at 0x4edbe8, -1.0 at
0x4edee8). **confirmed** (disassembly)

- Integer taps for x = -4..4: `k1[x] = trunc(10000*w(x,sigma1))`, `k2[x] = trunc(10000*w(x,sigma2))`.
  A tap is kept if k1 > 1000 or k2 > 1000. Max 9 taps. If fewer than 3 taps survive, use
  x = -1..1. Half width `h = (taps-1)/2` = ExtraLines.
- Sum equalisation (only when sigma2 != 0): the kernel with the smaller sum is scaled by
  sumLarger/sumSmaller. If the larger center tap exceeds 65500, both kernels are rescaled by
  65000/center and sums recomputed.
- Example: USMRadius 10 at full size gives sigma1 = 1.0, taps [3678, 10000, 3678], sum 17356.
  USMRadius 25 gives sigma1 = 2.5, 7 taps [2369, 5272, 8521, 10000, ...]. **confirmed** by the
  port's unit tests and the golden test.
- Precision (**confirmed**, disassembly of 0x3c06a8): `t = (float)((double)x / (double)sigma)`,
  `w = expf(-t*t)`, tap = `(uint)(w * 10000.0f)`. Sum equalisation keeps the larger sum as the
  divisor without recomputing it from the scaled taps.

Blur is separable: horizontal sum per line then vertical sum over a ring buffer of `taps`
lines, each pass `sum(v*k)/sum(k)` with integer division. Edges replicate: each line is padded
by h copies of its first/last pixel (PutBuffer 0x3c1290), the first line is pushed h+1 times,
and trailing lines are flushed by re-feeding the last line (`CLineCorrection::Finish` 0x3280fc,
`CorrectExtra` 0x3286d2). Output is delayed by h lines. **confirmed**

### II.2.4 Tone-dependent amount table (CalcAmountTab 0x3c037c), 16384 ints

If A < 1: every entry = A (constant; A = 0 means no sharpening, negative values soften).
Otherwise, with `Dc = min(D, 16383)`, `K = clamp(1638400/(A+100), 1000, 10000)`,
`g = (A+100)/16384`:

- v < Dc: `f = ((3Dc - K)/Dc^2) v^2 + v (3 - (6Dc - 2K)/Dc)`; `tab[v] = trunc(f*g - 100)`, or
  -100 if f <= 0 or f >= 16384.
- v >= Dc: `e = 16383 - Dc`, `f = ((16383 - K - 3e)/e^2)(v-Dc)^2 + 3(v-Dc) + K`;
  `tab[v] = trunc(f*g - 100)`, or A if f is out of (0, 16384).

f is a two-piece quadratic with f(Dc) = K, slope 3 at Dc, f(16383) = 16383, so the amount
rises from about -100 at black to about K*g - 100 at the dark limit and to A at white. For
A < 1538, K = 10000. **confirmed** (formula), **inferred** (interpretation). All of it is float
(f32) arithmetic. Above the dark limit f usually overshoots 16384 in the midtones (A = 100,
D = 640 peaks near v = 9523), where the table holds A itself; at white it is 16383*g - 100,
which truncates to A - 1. **confirmed** (port)

### II.2.5 Noise (threshold) table (CalcNoiseTab 0x3c05ce), 16384 bytes

`N = USMNoiseLimit*64`, `wdt = max(N >> 2, 128)`:
`noise[d] = 0` for d < N - wdt; `(d - (N - wdt))*255/wdt` for N - wdt <= d < N; `255` for d >= N.
With NoiseLimit 0 every entry is 255. **confirmed**

### II.2.6 Sharpen (0x3c1a2c) and Factor (0x3c19d6)

Mode without color noise (sigma2 == 0):
- Luma per pixel: `Y = (R*299 + G*587 + B*114)/1000` via `CColorManager::RGBToY` with the
  default CCIR 601 factors (`_fYccCCIR_601_1` = 0.299, 0.587, 0.114 at 0x4f3c80). USMColFactor
  is **not** used here. **confirmed**
- `Yb` = Gaussian blur of Y with k1.
- `Yc = min(Y, 16383)`, `d = min(|Yc - Yb|, 16383)`,
  `delta = trunc(noise[d] * tab[Yc] * (Y - Yb) / 25500)` (C integer division), 0 if A == 0.
- `out_c = clamp(in_c + delta, 0, 16383)` for c = R,G,B (same delta on all channels).
  With noise = 255, delta = tab*(Y - Yb)/100, so tab is a percentage. **confirmed**

Mode with color noise filter (sigma2 > 0), `RGBToYrbY` 0x2a3822 / `YrbYToRGB` 0x2a4096:
- LUTs built in `CColorManager::CColorManager` 0x2a5444: `sq[v] = trunc((v/16383)^2*16383)`
  (+0x8cc), `rt[v] = min(16383, trunc((v/16383)^0.5*16383))` (+0x8c4), and a cube-root float
  table (+0x8d0, Lab use). **confirmed**
- Forward: `R' = sq[R]` etc., `S = R'+G'+B'`, `I = clamp(S/3)`,
  `Y = (299R+587G+114B)/1000`, `r = clamp(R'*16383/S)`, `b = clamp(B'*16383/S)`
  (r = b = 0x1555 if S == 0).
- Blur Y with k1 and r, b with k2 (I is not blurred).
- Inverse with unblurred I: `S = 3I`, `R' = min(r*S/16383, 16383)`, `B' = min(b*S/16383, 16383)`,
  `G' = min(S - R' - B', 16383)`, then `R = rt[R']` etc. This blurs chromaticity in a
  gamma-2 linearised space while preserving intensity.
- USM delta from Y vs blurred Y is then added as above, but only if A > 0 (negative amounts
  are ignored in this mode). **confirmed**

### II.2.7 Other sharpen classes

- `CSharpenYcc` (0x3c22e0..0x3c29ac) is used only by the USM preview pane
  (`TUnsharpPreview::UpdateOffscreen` 0x10532c). Same tables and kernel (`CSharpen::CalcMatrix`
  0x3bfd8e, no chroma kernel). Its luma weights are `601_c * USMColFactor_c/100` normalized to
  sum 1 (`ResetYCC` 0x3c22e0); all-zero ColFactor falls back to 601. So **USMColFactor only
  affects the preview**, not the saved output. **confirmed**
- `CSharpen::Sharpen` (0x3bfb08) applies per-channel `out_c = in_c + ColFactor_c/100 * F *
  (in_c - blur_c)` with F from the mean of channels; no live caller found. **inferred**
- `CLabUSM` (0x31722c..0x317776): Setup builds an `exp(-(i/sigma)^2)` kernel truncated below
  0.05, but `CLabUSM::Sharpen` is an empty stub and there are no callers. Dead code. **confirmed**
- `CStatYCCVariance::Variance` (0x3dbbd0): running mean/variance statistics used by
  CFilmDetector only. Not part of the output pipeline. **confirmed**

## II.3. Noise reduction classes (camera only)

`CRGBNoiseReduction` (ctor 0x47d842, Run 0x47ecbc, ScalarLoop 0x47d956, SIMD loops, `Convert2LRB`
templates), base `CNoiseReduction` (0x47d3b4), `CNoiseInterface` (0x4d40c0, gain/CCD
sensitivity), `CTaskNoiseReduction::Run` (0x42fe4c, wraps `RawDeNoiser::ApplyToBayerData`) are
only instantiated from `CRawImageBuffer::FullCrop` (0x36e106, camera raw with Bayer
interpolation and lens correction), `CCamera` and `CX12Transfer`. They are not in the
Flextight path. Outline: converts to L/R/B planes (Convert2LRB), tiles the image across
CTaskQueues, parameters are camera gain, ISO factors and a window size. Not documented further.
**confirmed** (call sites), **inferred** (outline)

For scanners the only noise tools are the color noise filter (2.6) and the film repair grain
filter (4.4).

## II.4. Film repair: dust, scratches, grain (CFilmRepair*)

### II.4.1 Setup (CImageData::SetUpFilmRepairFilter 0x2ee392)

**confirmed**
- `CFilmRepair(bits=14, gamma=2.0)` (ctor 0x2c6cea); then SetFilmType(FilmType),
  `SetDataGamma(2.0 if the source is CScannerTIFF i.e. a 3F file, else 1.0)`,
  `SetImageResolution(dpi)` (scanner vtable+0x54), `SetImageWidth(pixels)`.
- `SetUserDustLevel(DustLevel/100)`, `SetUserScratchLevel(ScratchLevel/100)` (ScratchLevel
  +0x5e5, default 50, not a plist key), `SetShow(DustMark && preview)`, `SetGrainReduction`
  (+0x5e7, default false). DustLevel is +0x5e4, default 50.
- `CFilmRepair::Start` (0x2c7060): dust/scratch stage `CFilmRepairDust2` is created only if
  DustAction != 0 and user dust level > 0. Builds two 65536-entry LUTs (`SetDataTable`
  0x2c6580): forward `in(14-bit) -> 16-bit`, `out = round((v/16383)^gamma * 65535)`, and the
  inverse `16-bit -> 14-bit` with exponent 1/gamma. Repair therefore works in linear light
  (gamma 2.0 data from 3F files is squared). **confirmed** code, **inferred** "linear light"
- It also builds an RGB to Y/(R-Y)/(B-Y) matrix (0.299 0.587 0.114 / 0.701 -0.587 -0.114 /
  -0.299 -0.587 0.886) and its inverse for texture/YCC helpers.

### II.4.2 Dust detection (CFilmRepairDust2::FindDustAndScratch 0x2c9c00)

**confirmed** (core test), constants from ctor 0x2c8bdc:
- Window radius `r = round(dpi/450)`, window `n = 2r+1` square (sums kept as running column
  sums); values are pre-shifted right by `ceil(log2(n))` bits to avoid overflow.
- `k = 4*(1 - DustLevel/100)`; `N = n*n`.
- For each pixel and channel: `mu = sum/N`; candidate if `v < mu` and
  `(mu - v)^2 > k^2 * (sumsq - N*mu^2)/(N - 1)` (that is, darker than the local mean by more than
  k sample standard deviations). A pixel is marked dust (state 8) only if all three channels
  pass. DustLevel 50 means 2 sigma; higher DustLevel means more aggressive.
- Scratch tracing (`TraceScratch`, `SetScratch`, `IsScratch`) is enabled when scratch level > 0
  and r >= 4 (resolution >= about 1575 dpi). Details not decoded. **inferred**
- `CFilmRepairParams::SetUserDustLevel` (0x2cd868) also derives an integer DustThreshold
  (`(0.5 - L')*13000`, or `(0.5 - L')*6000 - 800` for film type 1, with `L' = 5L - 0.4` when
  L < 0.1); it is read only by the older `CFilmRepairDust` class. Scratch threshold is
  `(L - 0.5)*60000 - 5000` (or `*40000 - 2000`), min scratch length 0.5. **confirmed**

### II.4.3 Repair (CFilmRepairDamage, 0x2d3e52..0x2d55ac)

`RepairSmallArea` (0x2d4298): for each marked pixel, find the nearest unmarked pixel up, left,
right and down within 4 pixels; weight each found neighbor by `dmax/d_i`; result =
weighted mean per channel. Larger areas use `RepairArea`/`SeedFillSize`/`DistToGood` (not
decoded). Ghidra lost the weight multiplications (shows `*0.0`), so the exact weights are
**inferred**; the search is **confirmed**. `CFilmRepairHole` uses the per-channel high
thresholds; `CFilmRepairScratch` is a separate long-scratch tracer created only to compute the
border (`GetBorder` 0x2c5b08).

### II.4.4 Grain filter (CFilmRepair::GrainFilterAndLookup 0x2c73f2)

When GrainReduction is on: separable 3x3 median per channel (vertical median of three lines,
then horizontal median of three), with a coherence rule in `Median3RGB` (0x2c7a1a): if two or
more channels pick an outer sample in the same direction, the center pixel is kept for all
channels. Output passes through the inverse LUT back to 14 bits. **confirmed** (structure)

## II.5. Color management (CColorManager, CColorSyncManager)

### II.5.1 Profiles and placeholders

Profile slots in CColorManager (**confirmed**, setters 0x2a59d2..0x2a5b04): input +0x4,
RGB output +0x11c, CMYK output +0x234, Gray output +0x34c, factory +0x464, display +0x694.

Settings store CFileSpec dicts (`InputProfile`, `RGBProfile`, `CMYKProfile`, `GrayProfile`)
whose Name is usually a placeholder (`CColorManager::DefaultProfile` 0x2a30ae, `RealProfile`
0x2a5b4a):
- `.dp:` input: the scanner's ColorSync device profile (`GetDeviceProfile`, vtable+0xe4).
- `.dfR:` / `.dfC:` / `.dfG:`: the user's default RGB / CMYK / Gray output profile from
  preferences (`GetDefaultOutputProfile`, key DefaultOutProfiles).
All 114 shipped settings use these placeholders. **confirmed**

Factory input profile per model (`CScanner::FactoryProfile` 0x38ec90, jump table 0x4fb6e0,
registered with `CMSetDeviceFactoryProfiles` in `RegisterFactoryProfile` 0x3e41c):
models 1-4 "Flextight Precision"; 5, 10, 14 "Flextight X1 848 & 646"; 6 "Flextight Photo" or
"Flextight 343 v2"; 7, 8 "Flextight Progression"; 9 "Flextight 2848 v2"; 11 "Flextight 343 v2";
12, 13, 15 "Flextight X5 & 949". `CScannerSCSI::CalcModel` (0x391726) returns 5 for
"Flextight 848". So the **848 uses `vendor/profiles/Flextight X1 848 & 646.icc`** (scnr,
RGB to Lab, v2, A2B0/1/2 mft2 3x3 grid 17, 515-point TRCs). **confirmed**

Special names: "sRGB Profile.icc", "Adobe RGB (1998)", "Generic Gray Profile.icc"
(`SpecialProfileSpec` 0x2a3560).

### II.5.2 Color worlds (BuildColorWorld 0x40fea, ColorWorld 0x3c4d4)

eColorWorldType: 0 display, 2 output, 3 soft proof. eOutputColType: 0/2 RGB, 1 CMYK, 3 Gray.
**confirmed** (slot mapping), names **inferred**.

- Source profile: the input profile, or for Gray the synthesized gray profile (5.4).
- Display world (0): source -> display profile.
- Output world (2): source -> RGB/CMYK/Gray output profile.
- Soft proof world (3): source -> output -> display, built with `NCWConcatColorWorld` and spec
  {intent -1 (profile default), DeviceToPCS, input}, {intent 2, PCSToDevice, output},
  {intent 2, DeviceToPCS, output}, {intent 2, PCSToDevice, display} (when ColorSync >= 2.6).
  ColorSync intent 2 is Saturation; whether FlexColor meant that is unclear. **inferred**
- Worlds 0 and 2 use plain `CWConcatColorWorld` with the profiles' own default rendering
  intents (all shipped profiles have header intent 0, perceptual). No black point
  compensation option exists in this ColorSync API. **confirmed** code, **inferred** effect
- `ActualColorWorld` (0x40662) builds arbitrary chains from a CColorWorld list (intent 4 means
  profile default, transform 4 alternates DeviceToPCS / PCSToDevice); cached by
  `CColorManager::CachedColorWorld` (0x2a5876) with reference counts (CCachedColorWorld).

### II.5.3 Conversion and output encoding

**confirmed**
- `UseColorSync` (+0x5d0) maps to `SetConvertColors` (+0x7b5). When off, worlds other than
  display are not used: RGB passes through unchanged, CMYK uses the fallback below, Gray uses
  only the luma formula.
- RGB (`CColorSyncManager::RGBToRGB` 0x3db1e): 14-bit values `<< 2` to 16-bit, `CWMatchColors`
  in place, `>> 2` back. Corrected 14-bit data is treated as device RGB of the input profile.
- 8-bit RGB writer (`CRGBLineHandler::WriteLine` 0x2ef958): `byte = v14 >> 6`. 16-bit writer
  (`CRGB16LineHandler`): `v16 = v14 << 2`.
- CMYK (`RGBToCMYK` 0x3d9be): 14-bit `<< 2` to ColorSync, 8-bit CMYK = high byte of each
  16-bit result. Fallback without ColorSync (`CColorManager::RGBToCMYK` 0x2a2958):
  `C = (16383 - R) >> 6` (same for M, Y), `K = min(C, M, Y)`, then `C,M,Y -= K/20`.
- Gray (`CGrayLineHandler::WriteLine` 0x2ef750): `CColorManager::RGBToGray` 0x2a2a34
  `g = min(16383, trunc(0.2125R + 0.7154G + 0.0721B))`, then `GrayToGray` 0x3e11a through the
  gray world (`<<2`, match, `>>2`), output `>> 6` for 8-bit.

### II.5.4 Synthesized gray source profile (GrayProfile 0x40c84, BuildGrayProfile 0x409d2)

A scnr GRAY/XYZ v2.1 profile, white point D50 (0.9642, 1.0, 0.8249), single-gamma kTRC.
Gamma is fitted: for g = 1.2, 1.25, ... (37 steps, to 3.0) compare, for v = 0..65280 step 256,
L* of the input profile at R=G=B=v against L* of the gray profile at v (`GrayDiff` 0x3c868);
keep the g with the smallest sum of squared differences. Initial default 2.2. **confirmed**

### II.5.5 Embedding and soft proof

`GetProfileToEmbed` (0x2a508c), eModeType 0 RGB, 1 RGB16, 2 Gray, 3 LineArt, 4 CMYK, 5 Gray16
(same as the CLineCorrection Mode switch): by default the input profile is embedded; if
conversion is on and the output world is valid, the output profile (RGB, CMYK or Gray) is
embedded instead; unconverted gray gets the synthesized ".dGrayInput:" profile; LineArt gets
none. `EmbedProfile` key (+0x5d1) gates writing. `SoftProofOK` (0x2a5e60) requires ColorSync,
conversion on, and both an input and the mode's output profile. SoftProof (+0x5be) only
affects display. **confirmed**

## II.6. Reimplementation notes

- Keep the pipeline in 14-bit integers to match rounding; all clamps are to 0..16383.
- For a live 848 scan, effective USM amount = USMAmount + 120; for 3F reprocessing it is
  USMAmount as stored (the shipped negative presets therefore soften 3F files slightly).
  Decide whether to replicate this.
- Input profile for the 848: "Flextight X1 848 & 646.icc"; with ColorSync on, convert
  14-bit corrected RGB (scaled to 16-bit) from that profile to the chosen output profile
  using perceptual intent. FlexColor for Windows converts from the setting's named profile
  ("Flextight Input") instead, and Flexdrum follows it when that profile is installed (W.4).
- Blockers: exact UI ranges (PPob resources not decoded), dust repair weights for large areas
  and the scratch tracer, the CImageData+0x68 auto-USM trigger.

# Part W: FlexColor for Windows (4.8.9) and its stored preview

FlexColor 4.8.9 for Windows (`FlexColor.dll`, 32-bit, image base 0x70000000; addresses below are
in that image) runs the same correction code as the Mac 4.8.13 described above (the NEG
constants at 0x70735298..0x707352b4, `ColorMap14bit` 0x702D4B50 and `PrepareColorMap`
0x702d57b0 match it; one difference: Windows truncates the colour map output with no upper
clamp). What differs is the **corrected preview it stores in a 3F's IFD1**. Rendering IFD2 with
the classic engine as for a Mac file misses a Windows file by 4 to 7 levels (mean, per channel);
with the three differences below it comes within 0.07 to 0.09 levels on all three of the owner's
Windows files (`flexcolor_preview::reproduce`, golden test). Selected by the file's application
string (source info 0xB4C7): Windows writes `"English v. 4.8.9 (PC)"`, Mac `"4.8.13 Mac"`.

## W.1 The stored preview is the on-screen preview, display-converted (**confirmed** in code, **confirmed** numerically)

- The on-screen preview path 0x702dc370 runs: optional filter, `DarkColorFilter` (vt+0x1c,
  0x702d4f80, only when EnhancedShadow and FilmType 0), the final LUTs (+0x520/524/528),
  `ColorMap14bit`, then `CICMColorManager::RGBToRGB` 0x703fbed0 into the display's colours
  (world = SoftProof ? 3 : 0). There is **no sharpening and no `ApplyYGrad`** on this path.
- `RGBToRGB` builds a 16-bit `COLOR` array (`v << 2`, two `add dx,dx`), calls
  `TranslateColors(COLOR_RGB in and out)` and shifts `>> 2`.
- The world builder 0x703fada0 calls `CreateMultiProfileTransform([input, display], intents [0],
  1, flags 3 = BEST_MODE, cmm 0)`. The input is the colour manager's own profile (the setting's
  `InputProfile`, "Flextight Input"); the display is `MonitorFromWindow` → `EnumDisplayMonitors`
  → `GetICMProfileW` (0x703FC120; fallback 0x703FC710 uses `GetDC(NULL)`), on the owner's
  machine Windows' default "sRGB Color Space Profile.icm".
- Numerically: the classic engine, USM off, then exactly this Windows ICM call (mscms,
  `host::system_cmm_rgb14`) reproduces IFD1; with USM on the error is ~1.2 levels.
- So unlike a Mac scan (3f-format.md §5.2: its IFD1 is not ICC converted), a Windows IFD1 depends on
  the writing machine's monitor profile. A file from a machine with a calibrated monitor will not
  be reproduced with sRGB; the profile used is not recorded in the file.

## W.2 Little CMS does not reproduce Windows ICM on this profile (**confirmed** numerically)

"Flextight Input.icc" is an ICC v2 scanner profile with PCS Lab, matrix/TRC tags and A2B0/1/2
tables (header intent perceptual; intents 0, 1 and 2 give identical ICM results). Little CMS, with
the built-in or the Windows sRGB file, any intent, with or without black point compensation or
`NO_OPTIMIZE`, lands 1.65 / 0.44 / 0.35 levels (R/G/B) from FlexColor and about as far from mscms;
matrix/TRC only is 2.9. Exact reproduction therefore needs Windows ICM: elsewhere the golden test
falls back to Little CMS (`icc::convert_rgb14`) and only holds such files to 2.5 levels.

## W.3 The neutral (gray point) curves are off (**inferred**)

All three Windows files store Gray = (128, 94, 92, 90), as does FlexColor's "Negative RGB standard"
preset and the Pref.xml default. Inverting the ICM transform on IFD1 puts mid-tone blue about 130
(14-bit) below the classic engine with neutral curves on, independent of saturation, with signs
and size matching the single-point curves `(Gray[c], mean)` of §I.4.7. With the neutral curves
off (or Gray at 128) the remaining error is 0.07 to 0.09 levels with a signed mean of 0.00 to
0.02; with them on it is 1.26 / 0.14 / 0.67. The raw full-resolution develop agrees, so IFD2 is
not the cause. The Mac reference file (§14 of 3f-format.md, same scanner and setting) matches
with them on.

What turns them off is **not found**. Traced and ruled out:

- 0x702d7ac0 calls `SetEnabled` (vt+0x40, `mov [ecx+0x1C],al` at 0x70268b70) on each channel's
  neutral single-point curve (`CImageCorrection`+0x68+4c) with `ApplyHistogram(+0x121A) &&
  !byte[+0x121B]`; the single-point `Get14` 0x70268b30 returns x unchanged when +0x1C is 0. The
  constructor clears +0x121B, and the only writers, the gray-picker brackets at
  0x70024890/0x7002499f and 0x7003166a/0x700316b3, set it and clear it again symmetrically.
- `CalcNeutralCurves` 0x702d4840 sets x0 = Gray[c] (+0x538 + 2c) and y0 = mean; its
  remove-cast branch runs only for FilmType 0. The loader puts Gray into +0x536 (Shadow
  +0x11E6, Highlight +0x53E).
- The capture flow (~0x70248370..0x70248a00) sets ScannerType +0x11E4 = 2 and calls 0x702DCC60
  (`CalcNeutralCurves`, `CalculateFinalGradations` 0x702D4A20, `PrepareColorMap`); the only
  caller of the preview path 0x702DC370 is 0x7003823c.
- Also ruled out as causes: the dark noise level, `DarkColorFilter` (positives only), other input
  profiles (all much worse), the rendering intent, the display fallback, `FilmCurve` (camera
  only), the colour map and NEG constants.

Flexdrum reproduces it by setting Gray to 128 for the on-screen preview only
(`flexcolor_preview::on_screen_setting`). The classic engine itself is unchanged: exports
and the Mac scan preview keep the neutral curves, as FlexColor for Mac does. If a Windows file's
full-resolution export is ever compared with FlexColor for Windows' own TIFF, check whether the
neutral curves are off there too; the stored settings alone do not say.

## W.4 Exports convert from the setting's InputProfile (**confirmed** numerically)

A 35 mm Kodak Gold 200 strip on the 848, scanned interactively in FlexColor 4.8.9 for Windows
("Negative RGB standard", 300 ppi, 8-bit TIFF to Adobe RGB) and scanned again by Flexdrum
(classic engine, FlexColor's Auto levels copied in), compared in CIELAB:

| Flexdrum input profile | mean L\*a\*b\* (FlexColor 44.8 / -4.3 / 7.4) | db at L\* 40-60 |
|---|---|---|
| "Flextight X1 848 & 646" (the Mac factory profile, II.5.1) | 44.3 / -7.6 / 17.3 | +15.0 |
| "Flextight Input" (the profile the setting names) | 45.2 / -3.4 / 10.0 | +3.1 |

So Windows converts from the profile the setting names, "Flextight Input", installed with
FlexColor in `System32\spool\drivers\color`, as in W.1 for the preview. The rest of the gap is
within two separate scans. Flexdrum's `develop::color_source` therefore takes the installed
profile a classic setting names (`icc::named_input`) unless the user, `$FLEXDRUM_INPUT_PROFILE`
or `--input-profile` chose one; the 848 profile remains the fallback. Whether FlexColor for Mac
resolves a named profile the same way, or always uses the device profile of II.5.1, is not known.

The same comparison showed FlexColor's interactive Auto picking levels by a rule not yet found:
shadow 7 / 68 / 138 and highlight 173 / 224 / 238 (8-bit) on that strip, against 0 and
251 / 252 / 252 from its 3F Scan auto over the whole frame (which our port reproduces) and the
film base at 11 / 82 / 140.

## W.5 Files edited in FlexColor for Mac store the on-screen preview too (**confirmed** numerically)

Fifteen FlexColor 4.8.13 Mac files from another 848 (#968, IFD2 developed with the current
setting, 8-bit levels, mean per channel):

| Files | As the Mac scan preview | As the on-screen preview of W.1 and W.3, to sRGB |
|---|---|---|
| 6 with the default setting only | 0.01 to 0.06, max 1 | 3.4 to 9.3 |
| 8 edited color negatives, "Flextight Input" | 6 to 37 | 0.2 to 1.5 |
| 1 edited slide, "Flextight X1 848 & 646" | 9 to 13 | 1.3 to 1.5 |

- Every part is needed: USM off, neutral curves off, and the conversion from the profile that the
  setting names. On the slide, the other Flextight profiles are worse.
- On the negatives sRGB fits best of sRGB, Display P3, Adobe RGB and Generic RGB. The profile is
  not recorded in the file, so a machine with another display can differ (**inferred**).
- The rest is probably Little CMS against ColorSync, as in W.2 (**inferred**). The code path that
  writes this preview was not read.
- Nothing found in the file tells the two kinds apart. All 9 edited files have more than one saved
  setting and the 6 others have one, but an edit that replaces the only setting was not seen.
  `flexcolor_preview::reproduce` therefore develops both and keeps the closer one.
