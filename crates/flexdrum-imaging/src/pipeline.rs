//! Rendering: linear scanner data in, corrected 14-bit image out.
//!
//! Three engines share one interface. `Classic` reproduces FlexColor 4.8.13
//! (docs/re/image-pipeline.md); `negative::Modern` is a density-domain negative conversion in the
//! style of current tools; `slide::SlideEngine` renders positives with Print or Flat. Dust and
//! grain repair runs before any engine (`repair`, `dust`, `develop`). Output is 14-bit and
//! gamma-encoded; exports convert it to the output space with ICC (`icc`).

use serde::{Deserialize, Serialize};

use crate::color::{ColorMap, GrayMix, Lightness};
use crate::curves;
use crate::helpers::gray_flexcolor;
use crate::image::{Image, gamma2_lut};
use crate::negative::{self, NegativeParams};
use crate::settings::{FilmType, ImageCorrection};
use crate::sharpen::{self, ClassicSharpen};
use crate::slide::{SlideEngine, SlideParams};

/// Which engine renders a setting. Stored in the setting under `FlexdrumEngine`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "Engine")]
pub enum EngineChoice {
    Classic,
    Modern(NegativeParams),
    /// The modern slide engine (`slide`).
    Slide(SlideParams),
}

pub trait Engine: Send + Sync {
    /// Renders linear 14-bit RGB. Output is 14-bit, gamma-encoded, RGB even for gray modes.
    fn render(&self, linear: &Image) -> Image;
    fn grayscale(&self) -> bool {
        false
    }
    /// Lines of context above and below a row that its result depends on. A band of rows renders
    /// exactly as in the whole image when it is rendered with this many extra rows on each side.
    fn margin(&self) -> usize {
        0
    }
}

/// Fewest pixels worth a thread of their own: smaller images render in fewer bands.
const MIN_BAND_PIXELS: usize = 1 << 16;

#[cfg(test)]
thread_local! {
    /// Rows per band that [`band_rows`] gives on this thread, so tests can put band edges
    /// anywhere.
    pub(crate) static TEST_BAND_ROWS: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}

/// Rows per band to render a `width` x `height` image on every core.
pub(crate) fn band_rows(width: usize, height: usize) -> usize {
    #[cfg(test)]
    if let Some(rows) = TEST_BAND_ROWS.get() {
        return rows;
    }
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    height
        .div_ceil(threads)
        .max(MIN_BAND_PIXELS.div_ceil(width.max(1)))
        .max(1)
}

/// Runs `f(first row, band)` over bands of `rows` rows of `out`, each on a scoped thread (on
/// this one when a single band covers the image).
pub(crate) fn par_bands(out: &mut Image, rows: usize, f: impl Fn(usize, &mut [u16]) + Sync) {
    par_rows(&mut out.data, out.width * 3, rows, f);
}

/// [`par_bands`] over any row-major buffer with `line` elements per row.
pub(crate) fn par_rows<T: Send>(
    data: &mut [T],
    line: usize,
    rows: usize,
    f: impl Fn(usize, &mut [T]) + Sync,
) {
    if line == 0 || data.is_empty() {
        return;
    }
    let rows = rows.max(1);
    if rows * line >= data.len() {
        f(0, data);
        return;
    }
    std::thread::scope(|s| {
        for (i, band) in data.chunks_mut(rows * line).enumerate() {
            let f = &f;
            s.spawn(move || f(i * rows, band));
        }
    });
}

/// A `width` x `height` row-major buffer whose rows `f(y, row)` fills, in bands on every core.
pub(crate) fn par_fill<T: Copy + Default + Send>(
    width: usize,
    height: usize,
    f: impl Fn(usize, &mut [T]) + Sync,
) -> Vec<T> {
    let mut out = vec![T::default(); width * height];
    fill_rows(&mut out, width, f);
    out
}

/// Fills the rows (`width` long) of `out` with `f(y, row)`, in bands on every core.
pub(crate) fn fill_rows<T: Send>(out: &mut [T], width: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let height = out.len() / width.max(1);
    par_rows(out, width, band_rows(width, height), |y0, band| {
        for (y, row) in (y0..).zip(band.chunks_exact_mut(width)) {
            f(y, row);
        }
    });
}

/// The engine for a setting. Gray Modes make gray output; `mix` is how the modern engines derive
/// it (the classic engine always uses FlexColor's `RGBToGray`). `scale` is the render's size over
/// the full scan (1 for exports), which sets the classic engine's sharpening radius.
pub fn engine(
    choice: &EngineChoice,
    c: &ImageCorrection,
    dark_std_dev: f32,
    mix: GrayMix,
    scale: f32,
) -> Box<dyn Engine> {
    match choice {
        EngineChoice::Classic => Box::new(Classic::new(c, dark_std_dev, scale)),
        EngineChoice::Modern(p) => Box::new(
            negative::Modern::new(p.clone(), c.is_gray().then_some(mix))
                .with_curves(curves::gradation_luts(c, c.is_gray())),
        ),
        EngineChoice::Slide(p) => Box::new(
            SlideEngine::new(p.clone(), c.is_gray().then_some(mix))
                .with_curves(curves::gradation_luts(c, c.is_gray())),
        ),
    }
}

/// FlexColor's scanner path: gamma 2.0, EnhancedShadow, per-channel LUT, color map, lightness,
/// then USM and color noise filter, then gray conversion for gray Modes.
pub struct Classic {
    gamma2: Vec<u16>,
    luts: [Vec<u16>; 3],
    color_map: Option<ColorMap>,
    lightness: Option<Lightness>,
    dark: Option<DarkColorFilter>,
    sharpen: Option<ClassicSharpen>,
    gray: bool,
}

impl Classic {
    /// `scale` is the render's size over the full scan; see [`sharpen::Params::new`].
    pub fn new(c: &ImageCorrection, dark_std_dev: f32, scale: f32) -> Classic {
        let luts = curves::final_luts(c);
        let lightness = Lightness::new(c);
        // Flexdrum renders from stored scan data, which FlexColor treats as a file (no +120).
        let params = sharpen::Params::new(
            c,
            &luts,
            lightness.as_ref(),
            dark_std_dev,
            scale,
            sharpen::Source::File,
        );
        Classic {
            gamma2: gamma2_lut(),
            luts,
            color_map: ColorMap::new(c),
            lightness,
            dark: DarkColorFilter::new(c, dark_std_dev),
            sharpen: ClassicSharpen::new(params),
            gray: c.is_gray(),
        }
    }

    fn line(&self, src: &[u16], dst: &mut [u16]) {
        for (s, d) in src
            .as_chunks::<3>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<3>().0.iter_mut())
        {
            let mut px = [0u16; 3];
            for c in 0..3 {
                px[c] = self.gamma2[usize::from(s[c].min(16383))];
            }
            if let Some(f) = &self.dark {
                f.apply(&mut px);
            }
            for c in 0..3 {
                px[c] = self.luts[c][usize::from(px[c])];
            }
            if let Some(m) = &self.color_map {
                m.apply(&mut px);
            }
            if let Some(l) = &self.lightness {
                l.apply(&mut px);
            }
            d.copy_from_slice(&px);
        }
    }
}

impl Classic {
    /// [`Engine::render`] in bands of `rows` rows, each on its own thread. Every split gives
    /// the same image.
    fn render_bands(&self, linear: &Image, rows: usize) -> Image {
        // FlexColor converts to gray in the line handler, after the filters.
        let gray = |band: &mut [u16]| {
            if self.gray {
                for px in band.as_chunks_mut::<3>().0 {
                    *px = [gray_flexcolor(px); 3];
                }
            }
        };
        let line = linear.width * 3;
        let mut out = Image::new(linear.width, linear.height);
        par_bands(&mut out, rows, |y0, band| {
            for (y, dst) in (y0..).zip(band.chunks_exact_mut(line)) {
                self.line(linear.row(y), dst);
            }
            if self.sharpen.is_none() {
                gray(band);
            }
        });
        if let Some(s) = &self.sharpen {
            let corrected = out;
            out = Image::new(linear.width, linear.height);
            par_bands(&mut out, rows, |y0, band| {
                s.apply_rows(&corrected, y0, band);
                gray(band);
            });
        }
        out
    }
}

impl Engine for Classic {
    fn render(&self, linear: &Image) -> Image {
        self.render_bands(linear, band_rows(linear.width, linear.height))
    }

    fn grayscale(&self) -> bool {
        self.gray
    }

    fn margin(&self) -> usize {
        self.sharpen.as_ref().map_or(0, ClassicSharpen::margin)
    }
}

/// `DarkColorFilter` 0x2ec024: neutralises noise near black on positives with EnhancedShadow.
struct DarkColorFilter {
    s: [f64; 3],
    t1: f64,
    t2: f64,
}

impl DarkColorFilter {
    fn new(c: &ImageCorrection, dark_std_dev: f32) -> Option<DarkColorFilter> {
        if !c.enhanced_shadow.unwrap_or(false) || c.film() != FilmType::Positive {
            return None;
        }
        let p = f64::from(dark_std_dev).min(10.0);
        let n = p.sqrt() * 3.0 + 10.0;
        let sh = c.shadow4();
        let s = [1, 2, 3].map(|i| (sh[i] * sh[i]) as f64 / 16383.0);
        let ms = s.iter().sum::<f64>() / 3.0;
        Some(DarkColorFilter {
            s,
            t1: ms + n,
            t2: ms + 4.0 * n,
        })
    }

    fn apply(&self, px: &mut [u16; 3]) {
        let v = px.map(f64::from);
        let avg = v.iter().sum::<f64>() / 3.0;
        if avg >= self.t2 {
            return;
        }
        let w = if avg < self.t1 {
            0.0
        } else {
            (avg - self.t1) / (self.t2 - self.t1)
        };
        let dev: f64 = (0..3).map(|c| v[c] - self.s[c]).sum();
        for c in 0..3 {
            px[c] = (self.s[c] + (1.0 - w) * (dev / 3.0) + (v[c] - self.s[c]) * w)
                .clamp(0.0, 16383.0) as u16;
        }
    }
}

/// Histogram auto levels (`CalculateAutoDensity` in histogram mode, §I.3) from a linear preview.
/// Sets Highlight/Shadow for R, G, B.
pub fn auto_levels(c: &mut ImageCorrection, preview_linear: &Image) {
    let g2 = gamma2_lut();
    let gneg = curves::gamma_neg(c.film(), c.enhanced_shadow.unwrap_or(false));
    let mut hist = [[0u64; 256]; 3];
    for px in preview_linear.data.as_chunks::<3>().0 {
        for ch in 0..3 {
            let v = gneg[usize::from(g2[usize::from(px[ch].min(16383))])].clamp(0, 16383);
            hist[ch][(v >> 6) as usize] += 1;
        }
    }
    let area = |h: &[u64; 256], from_shadow: bool, pct: i64| -> i64 {
        let total: u64 = h.iter().sum();
        let f = if pct == 0 {
            0.008
        } else {
            (pct as f64 / 100.0).max(0.0)
        };
        let limit = f * total as f64;
        let mut cum = 0u64;
        let order: Box<dyn Iterator<Item = usize>> = if from_shadow {
            Box::new(0..256)
        } else {
            Box::new((0..256).rev())
        };
        let mut last = if from_shadow { 0 } else { 255 };
        for i in order {
            cum += h[i];
            last = i;
            if cum as f64 > limit {
                break;
            }
        }
        last as i64
    };
    let (auto_s, auto_h) = (c.auto_shadow.unwrap_or(0), c.auto_highlight.unwrap_or(0));
    let mut lo = [0i64; 3];
    let mut hi = [0i64; 3];
    for ch in 0..3 {
        lo[ch] = area(&hist[ch], true, auto_s.max(0)) << 6;
        hi[ch] = area(&hist[ch], false, auto_h.max(0)) << 6;
    }
    if !c.remove_cast_shadow.unwrap_or(false) {
        lo = [*lo.iter().min().unwrap(); 3];
    }
    if !c.remove_cast_highlight.unwrap_or(false) {
        hi = [*hi.iter().max().unwrap(); 3];
    }
    for ch in 0..3 {
        let range = hi[ch] - lo[ch];
        if auto_s <= -2 {
            lo[ch] = (lo[ch] + auto_s * range / 100).max(0);
        }
        if auto_h <= -2 {
            hi[ch] = (hi[ch] - auto_h * range / 100).min(16383);
        }
    }
    let mut highlight = c.highlight4().to_vec();
    let mut shadow = c.shadow4().to_vec();
    for ch in 0..3 {
        shadow[ch + 1] = lo[ch];
        highlight[ch + 1] = hi[ch].max(lo[ch] + 64);
    }
    c.highlight = Some(highlight);
    c.shadow = Some(shadow);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn ramp() -> Image {
        let mut img = Image::new(256, 1);
        for x in 0..256 {
            let v = (x * 64) as u16;
            img.data[x * 3..x * 3 + 3].copy_from_slice(&[v, v / 2, v / 4]);
        }
        img
    }

    /// Deterministic noise over a ramp, so neighborhood stages have edges to work on.
    pub(crate) fn noisy(w: usize, h: usize) -> Image {
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut img = Image::new(w, h);
        for (i, v) in img.data.iter_mut().enumerate() {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            *v = ((i * 16383 / (w * h * 3)) as u64 + s % 2048).min(16383) as u16;
        }
        img
    }

    /// Band heights that put band edges everywhere, plus one band larger than the image.
    pub(crate) fn band_splits(h: usize) -> Vec<usize> {
        vec![1, 2, 3, 5, h.saturating_sub(1).max(1), h + 7]
    }

    #[test]
    fn classic_bands_match_one_pass() {
        let sharp = |c: ImageCorrection| ImageCorrection {
            usm_amount: Some(150),
            usm_radius: Some(15),
            color_noise_radius: Some(20),
            ..c
        };
        let corrections = [
            ImageCorrection::positive(),
            ImageCorrection::color_negative(),
            ImageCorrection::bw_negative(),
            sharp(ImageCorrection::positive()),
            sharp(ImageCorrection::color_negative()),
            sharp(ImageCorrection::bw_negative()),
            sharp(ImageCorrection {
                enhanced_shadow: Some(true),
                ..ImageCorrection::positive()
            }),
        ];
        for (w, h) in [(37, 23), (1, 1), (3, 2), (2, 5)] {
            let img = noisy(w, h);
            for c in &corrections {
                for scale in [1.0, 0.3] {
                    let e = Classic::new(c, 2.0, scale);
                    let whole = e.render_bands(&img, h);
                    for rows in band_splits(h) {
                        assert!(e.render_bands(&img, rows) == whole, "{w}x{h} rows {rows}");
                    }
                    assert!(e.render(&img) == whole, "{w}x{h}");
                }
            }
        }
    }

    /// Enhanced shadow detail (`DarkColorFilter`, §I.4.8) against the documented formula worked
    /// by hand: Shadow 960 gives s = 56.25, dark std dev 2 gives n = 14.24, so t1 = 70.50 and
    /// t2 = 113.22.
    #[test]
    fn enhanced_shadow_matches_the_documented_formula() {
        let c = ImageCorrection {
            enhanced_shadow: Some(true),
            shadow: Some(vec![0, 960, 960, 960]),
            ..ImageCorrection::positive()
        };
        let f = DarkColorFilter::new(&c, 2.0).unwrap();
        for (px, want) in [
            // Below t1: w = 0, every channel at s + dev / 3.
            ([30, 61, 42], [44, 44, 44]),
            // Between: w = 0.074, mostly neutralised.
            ([62, 88, 71], [72, 74, 73]),
            // Above t2: untouched.
            ([200, 100, 150], [200, 100, 150]),
        ] {
            let mut got = px;
            f.apply(&mut got);
            assert_eq!(got, want, "{px:?}");
        }
        // Only positives, and only when asked.
        assert!(DarkColorFilter::new(&ImageCorrection::positive(), 2.0).is_none());
        let neg = ImageCorrection {
            enhanced_shadow: Some(true),
            ..ImageCorrection::color_negative()
        };
        assert!(DarkColorFilter::new(&neg, 2.0).is_none());
    }

    #[test]
    fn small_images_render_in_one_band() {
        assert!(band_rows(100, 100) >= 100);
        let mut empty = Image::new(0, 4);
        par_bands(&mut empty, 1, |_, _| panic!("no rows to render"));
    }

    #[test]
    fn classic_positive_is_monotone() {
        let out = Classic::new(&ImageCorrection::positive(), 2.0, 1.0).render(&ramp());
        let g: Vec<u16> = out.data.chunks(3).map(|p| p[1]).collect();
        assert!(g.windows(2).all(|w| w[1] >= w[0]));
    }

    #[test]
    fn auto_levels_removes_cast_when_asked() {
        let mut c = ImageCorrection {
            remove_cast_highlight: Some(true),
            remove_cast_shadow: Some(true),
            ..ImageCorrection::positive()
        };
        auto_levels(&mut c, &ramp());
        let h = c.highlight4();
        assert!(h[1] > h[2] && h[2] > h[3], "{h:?}");
    }

    #[test]
    fn gray_mode_outputs_equal_channels() {
        let c = ImageCorrection {
            mode: Some(2),
            ..ImageCorrection::positive()
        };
        let out = Classic::new(&c, 2.0, 1.0).render(&ramp());
        assert!(out.data.chunks(3).all(|p| p[0] == p[1] && p[1] == p[2]));
    }
}
