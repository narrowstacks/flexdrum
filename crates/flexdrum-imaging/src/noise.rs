//! Flexdrum's own noise reduction for the Print and Flat engines, next to the FlexColor port's
//! color noise filter ([`crate::sharpen`]) and grain filter ([`crate::repair`]).
//!
//! The developed picture is split into luminance and color, and each into bands of detail from
//! fine to coarse (an undecimated B3 spline wavelet transform). In every band, detail whose local
//! energy is under a threshold is grain and fades; detail above it stays. The sizes are in microns
//! on the film, so one setting looks alike at any resolution, and a small view, where the grain is
//! averaged away already, is left alone. Nothing is measured from the whole picture: a pixel
//! depends only on those within [`Denoise::margin`], so bands and tiles match the whole render.

use serde::{Deserialize, Serialize};

use crate::helpers::round14;
use crate::image::Image;
use crate::pipeline::Engine;
use crate::sharpen::modern::ASSUMED_DPI;

/// A setting's noise reduction, in slider units. Stored under `FlexdrumNoise`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct NoiseReduction {
    /// How much of the grain (luminance noise) goes, percent; 0 is off.
    pub grain: f32,
    /// The size of the coarsest grain that fades fully, in microns on the film.
    pub grain_size: f32,
    /// How much edges and texture are kept from the grain reduction, percent.
    pub detail: f32,
    /// How much of the color noise goes, percent; 0 is off.
    pub color: f32,
    /// The size of the coarsest color specks that fade fully, in microns on the film.
    pub color_size: f32,
    /// Moves the effect to the dark tones (above 0) or the light tones (below 0), percent.
    pub shadows: f32,
}

impl NoiseReduction {
    /// Off, with the sizes and detail a user starts from.
    pub const DEFAULT: NoiseReduction = NoiseReduction {
        grain: 0.0,
        grain_size: 15.0,
        detail: 50.0,
        color: 0.0,
        color_size: 30.0,
        shadows: 0.0,
    };

    /// Whether it changes a picture.
    pub fn active(&self) -> bool {
        self.grain > 0.0 || self.color > 0.0
    }
}

impl Default for NoiseReduction {
    fn default() -> NoiseReduction {
        NoiseReduction::DEFAULT
    }
}

/// The most bands of detail; the coarsest is 16 pixels wide. More would make tiles read far
/// around themselves.
const MAX_BANDS: usize = 5;

/// Side of the squares the filter works on, so its planes stay small whatever the picture's size.
const SQUARE: usize = 512;

/// Thresholds at 100% for detail up to [`REF_UM`], on a 0..1 scale of the encoded picture; they
/// fall as the detail gets larger.
const GRAIN_LIMIT: f32 = 0.07;
const COLOR_LIMIT: f32 = 0.12;
const REF_UM: f32 = 8.0;

/// The luminance slope that counts as an edge, in thresholds of its band.
const EDGE: f32 = 1.4;

/// Weights of red and blue in the luminance the filter keeps apart from color; green has the rest.
const KR: f32 = 0.2126;
const KB: f32 = 0.0722;

/// The low-pass filter of the wavelet transform, and the window that detail's energy is averaged
/// over.
const B3: [f32; 5] = [1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0];
const WINDOW: [f32; 3] = [0.25, 0.5, 0.25];

/// [`NoiseReduction`] built for one render.
pub struct Denoise {
    /// Threshold per band; empty when grain or color is off.
    grain: Vec<f32>,
    color: Vec<f32>,
    /// The slope of the smoothed luminance that counts as an edge, per band.
    edge: [f32; MAX_BANDS],
    detail: f32,
    shadows: f32,
}

impl Denoise {
    /// For pixels at `dpi` (the scan's resolution times the render's scale; 0 reads as
    /// [`ASSUMED_DPI`]). None when it would change nothing: it is off, or a pixel is larger than
    /// the noise.
    pub fn new(p: &NoiseReduction, dpi: f64) -> Option<Denoise> {
        let dpi = if dpi > 0.0 { dpi } else { ASSUMED_DPI };
        let pixel = (25_400.0 / dpi) as f32;
        // Grain fades with the area it is averaged over, so with the size of the detail.
        let falloff = |j: usize| (REF_UM / (pixel * (1 << j) as f32)).min(1.0);
        let bands = |amount: f32, size: f32, limit: f32| -> Vec<f32> {
            let amount = (amount / 100.0).clamp(0.0, 1.0);
            let mut v: Vec<f32> = (0..MAX_BANDS)
                .map(|j| {
                    let um = pixel * (1 << j) as f32;
                    // Whole up to the size, then out over one more band.
                    let part = (1.0 + (size / um).log2()).clamp(0.0, 1.0);
                    amount * limit * part * falloff(j)
                })
                .collect();
            v.truncate(v.iter().rposition(|t| *t > 1e-5).map_or(0, |i| i + 1));
            v
        };
        let d = Denoise {
            grain: bands(p.grain, p.grain_size, GRAIN_LIMIT),
            color: bands(p.color, p.color_size, COLOR_LIMIT),
            edge: std::array::from_fn(|j| EDGE * GRAIN_LIMIT * falloff(j)),
            detail: (p.detail / 100.0).clamp(0.0, 1.0),
            shadows: (p.shadows / 100.0).clamp(-1.0, 1.0),
        };
        (d.bands() > 0).then_some(d)
    }

    fn bands(&self) -> usize {
        self.grain.len().max(self.color.len())
    }

    /// Rows (and columns) of context the filter reads around each pixel.
    pub fn margin(&self) -> usize {
        // Band j reads 2 * 2^j around it for its low-pass, and 2^j more for its energy and slope.
        match self.bands() {
            0 => 0,
            n => 2 * ((1 << n) - 1) + (1 << (n - 1)),
        }
    }

    /// Filters a developed image (14-bit, encoded). The picture's edge pixels repeat outward.
    pub fn apply(&self, img: &Image) -> Image {
        let (w, h) = (img.width, img.height);
        let mut out = Image::new(w, h);
        let rows = crate::pipeline::band_rows(w, h).min(SQUARE);
        crate::pipeline::par_bands(&mut out, rows, |y0, band| {
            let mut work = Work::default();
            for x0 in (0..w).step_by(SQUARE) {
                self.square(img, (x0, y0), SQUARE.min(w - x0), band, &mut work);
            }
        });
        out
    }

    /// Filters the columns from `x0`, `cols` of them, of a band of rows that starts at `y0`.
    fn square(
        &self,
        img: &Image,
        (x0, y0): (usize, usize),
        cols: usize,
        band: &mut [u16],
        work: &mut Work,
    ) {
        let (w, h, m) = (img.width, img.height, self.margin());
        let rows = band.len() / (3 * w);
        let (bw, bh) = (cols + 2 * m, rows + 2 * m);
        let Work {
            planes: [luma, red, blue],
            scratch,
        } = work;
        for p in [&mut *luma, red, blue] {
            p.resize(bw * bh, 0.0);
        }
        let src = img.data.as_chunks::<3>().0;
        for y in 0..bh {
            let line = &src[(y0 + y).saturating_sub(m).min(h - 1) * w..][..w];
            let at = y * bw..(y + 1) * bw;
            let planes = luma[at.clone()]
                .iter_mut()
                .zip(&mut red[at.clone()])
                .zip(&mut blue[at]);
            for (x, ((l, r), b)) in planes.enumerate() {
                let px = line[(x0 + x).saturating_sub(m).min(w - 1)];
                let [pr, pg, pb] = px.map(|v| f32::from(v.min(16383)) * (1.0 / 16383.0));
                *l = KR * pr + (1.0 - KR - KB) * pg + KB * pb;
                *r = pr - *l;
                *b = pb - *l;
            }
        }
        // Color first: it reads its tones from the luminance as it was.
        self.filter(&self.color, [red, blue], Some(luma), bw, scratch);
        self.filter(&self.grain, [luma], None, bw, scratch);
        for (y, line) in band.chunks_exact_mut(3 * w).enumerate() {
            let at = (y + m) * bw + m;
            let at = at..at + cols;
            let line = &mut line.as_chunks_mut::<3>().0[x0..x0 + cols];
            let planes = luma[at.clone()].iter().zip(&red[at.clone()]).zip(&blue[at]);
            for (d, ((l, r), b)) in line.iter_mut().zip(planes) {
                // Green from the luminance: KR * red + KB * blue + KG * green is `l`.
                let g = l - (KR * r + KB * b) / (1.0 - KR - KB);
                *d = [l + r, g, l + b].map(|v| round14(v * 16383.0));
            }
        }
    }

    /// Takes the noise out of `planes`, `w` wide, band by band; their energies count together.
    /// For color, `luma` has the tones; None for the luminance itself, which keeps its edges.
    fn filter<const N: usize>(
        &self,
        limits: &[f32],
        mut planes: [&mut Vec<f32>; N],
        luma: Option<&[f32]>,
        w: usize,
        s: &mut Scratch,
    ) {
        let n = planes[0].len();
        s.resize(n);
        for (c, p) in s.smooth.iter_mut().zip(&planes) {
            c.copy_from_slice(p);
        }
        for (j, &limit) in limits.iter().enumerate() {
            let step = 1 << j;
            s.energy.fill(0.0);
            for (c, low) in s.smooth.iter_mut().zip(&mut s.low).take(N) {
                blur(c, low, &mut s.along, w, &B3, step);
                // What is left of the smooth plane is this band's detail.
                for ((c, low), e) in c.iter_mut().zip(&*low).zip(&mut s.energy) {
                    *c -= low;
                    *e += *c * *c;
                }
            }
            blur(&s.energy, &mut s.local, &mut s.along, w, &WINDOW, step);
            let tones = luma.unwrap_or(&s.low[0]);
            let edges = (luma.is_none() && self.detail > 0.0).then_some(&s.low[0]);
            for y in 0..n / w {
                let row = y * w..(y + 1) * w;
                for (e, tone) in s.local[row.clone()].iter_mut().zip(&tones[row.clone()]) {
                    // The energy becomes the share of the detail that goes.
                    let t = limit * (1.0 + self.shadows * (1.0 - 2.0 * tone)).max(0.0);
                    let (e2, t4) = (*e * *e, (t * t) * (t * t));
                    *e = t4 / (e2 + t4 + 1e-20);
                }
                if let Some(low) = edges {
                    self.keep_edges(low, y, w, step, self.edge[j], &mut s.local[row]);
                }
            }
            for ((p, detail), low) in planes.iter_mut().zip(&mut s.smooth).zip(&s.low) {
                for ((p, d), gone) in p.iter_mut().zip(&*detail).zip(&s.local) {
                    *p -= d * gone;
                }
                detail.copy_from_slice(low);
            }
        }
    }

    /// Lowers the shares `gone` of row `y` where the smoothed luminance slopes: an edge there is
    /// in the picture, not in the grain.
    fn keep_edges(
        &self,
        low: &[f32],
        y: usize,
        w: usize,
        step: usize,
        edge: f32,
        gone: &mut [f32],
    ) {
        let h = low.len() / w;
        let up = &low[y.saturating_sub(step) * w..][..w];
        let down = &low[(y + step).min(h - 1) * w..][..w];
        let row = &low[y * w..][..w];
        // The outer columns are the margin, which nothing reads.
        for x in step..w.saturating_sub(step) {
            let (dx, dy) = (row[x + step] - row[x - step], down[x] - up[x]);
            let slope = dx * dx + dy * dy;
            gone[x] *= 1.0 - self.detail * slope / (slope + edge * edge);
        }
    }
}

/// The planes a square is worked on in, kept from one square to the next.
#[derive(Default)]
struct Work {
    /// Luminance, and red and blue less the luminance.
    planes: [Vec<f32>; 3],
    scratch: Scratch,
}

#[derive(Default)]
struct Scratch {
    smooth: [Vec<f32>; 2],
    low: [Vec<f32>; 2],
    energy: Vec<f32>,
    local: Vec<f32>,
    along: Vec<f32>,
}

impl Scratch {
    fn resize(&mut self, n: usize) {
        let [a, b] = &mut self.smooth;
        let [c, d] = &mut self.low;
        for p in [
            a,
            b,
            c,
            d,
            &mut self.energy,
            &mut self.local,
            &mut self.along,
        ] {
            p.resize(n, 0.0);
        }
    }
}

/// `src` (`w` wide) through `taps`, `step` pixels apart, along rows and then columns into `out`.
/// `along` is room to work in. Edges are clamped.
fn blur(src: &[f32], out: &mut [f32], along: &mut [f32], w: usize, taps: &[f32], step: usize) {
    let (h, r) = (src.len() / w, taps.len() / 2 * step);
    let mut line = vec![0.0f32; w + 2 * r];
    for (src, along) in src.chunks_exact(w).zip(along.chunks_exact_mut(w)) {
        line[..r].fill(src[0]);
        line[r..r + w].copy_from_slice(src);
        line[r + w..].fill(src[w - 1]);
        along.fill(0.0);
        for (i, t) in taps.iter().enumerate() {
            for (a, v) in along.iter_mut().zip(&line[i * step..]) {
                *a += t * v;
            }
        }
    }
    for (y, out) in out.chunks_exact_mut(w).enumerate() {
        out.fill(0.0);
        for (i, t) in taps.iter().enumerate() {
            let yy = (y + i * step).saturating_sub(r).min(h - 1);
            for (o, v) in out.iter_mut().zip(&along[yy * w..][..w]) {
                *o += t * v;
            }
        }
    }
}

/// An engine followed by the noise reduction.
pub struct Denoised {
    inner: Box<dyn Engine>,
    denoise: Denoise,
}

impl Denoised {
    pub fn new(inner: Box<dyn Engine>, denoise: Denoise) -> Denoised {
        Denoised { inner, denoise }
    }
}

impl Engine for Denoised {
    fn render(&self, linear: &Image) -> Image {
        self.denoise.apply(&self.inner.render(linear))
    }

    fn grayscale(&self) -> bool {
        self.inner.grayscale()
    }

    fn margin(&self) -> usize {
        self.inner.margin() + self.denoise.margin()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helpers::luminance_709;
    use crate::pipeline::TEST_BAND_ROWS;

    const FULL: NoiseReduction = NoiseReduction {
        grain: 100.0,
        color: 100.0,
        ..NoiseReduction::DEFAULT
    };

    /// `base` with the same noise of `sigma` (14-bit) in each channel: `gray` for luminance
    /// noise, otherwise its own per channel.
    fn grainy(w: usize, h: usize, sigma: f32, gray: bool, base: impl Fn(usize) -> f32) -> Image {
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut unit = || {
            // The sum of 12 uniform values, close to a normal one.
            (0..12).fold(-6.0, |a, _| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                a + (s >> 40) as f32 / (1u64 << 24) as f32
            })
        };
        let mut img = Image::new(w, h);
        for (i, px) in img.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let one = unit();
            *px = std::array::from_fn(|_| {
                let n = if gray { one } else { unit() };
                round14(base(i % w) + sigma * n)
            });
        }
        img
    }

    /// The standard deviation of `f` over the columns `x`.
    fn spread(img: &Image, x: std::ops::Range<usize>, f: impl Fn(&[u16; 3]) -> f32) -> f32 {
        let v: Vec<f32> = img
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .enumerate()
            .filter(|(i, _)| x.contains(&(i % img.width)))
            .map(|(_, p)| f(p))
            .collect();
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        (v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / v.len() as f32).sqrt()
    }

    fn luma(p: &[u16; 3]) -> f32 {
        luminance_709(p.map(f32::from))
    }

    fn color(p: &[u16; 3]) -> f32 {
        f32::from(p[2]) - luma(p)
    }

    #[test]
    fn off_or_too_small_to_see_is_no_filter() {
        assert!(Denoise::new(&NoiseReduction::DEFAULT, 3200.0).is_none());
        assert!(Denoise::new(&FULL, 3200.0).is_some());
        // A small view averages the grain away.
        assert!(Denoise::new(&FULL, 200.0).is_none());
    }

    #[test]
    fn grain_fades_and_an_edge_stays() {
        let step = |x: usize| if x < 60 { 5000.0 } else { 11000.0 };
        let img = grainy(120, 100, 400.0, true, step);
        let out = Denoise::new(&FULL, 3200.0).unwrap().apply(&img);
        let (before, after) = (spread(&img, 0..40, luma), spread(&out, 0..40, luma));
        assert!(after < 0.4 * before, "{before} -> {after}");
        // The first columns on both sides of the edge keep most of its height.
        let mean = |x: usize| (0..100).map(|y| f32::from(out.pixel(x, y)[1])).sum::<f32>() / 100.0;
        assert!(mean(60) - mean(59) > 5000.0, "{} {}", mean(59), mean(60));
    }

    #[test]
    fn color_noise_leaves_the_luminance() {
        let img = grainy(100, 80, 500.0, false, |_| 8000.0);
        let p = NoiseReduction { grain: 0.0, ..FULL };
        let out = Denoise::new(&p, 3200.0).unwrap().apply(&img);
        let (before, after) = (spread(&img, 0..100, color), spread(&out, 0..100, color));
        assert!(after < 0.4 * before, "{before} -> {after}");
        for (a, b) in img
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .zip(out.data.as_chunks::<3>().0)
        {
            assert!((luma(a) - luma(b)).abs() < 1.0, "{a:?} {b:?}");
        }
    }

    #[test]
    fn gray_stays_gray() {
        let img = grainy(60, 50, 400.0, true, |_| 7000.0);
        let out = Denoise::new(&FULL, 3200.0).unwrap().apply(&img);
        assert!(
            out.data
                .as_chunks::<3>()
                .0
                .iter()
                .all(|p| p[0] == p[1] && p[1] == p[2])
        );
    }

    #[test]
    fn shadows_moves_the_effect_between_the_tones() {
        let tones = |x: usize| if x < 60 { 2500.0 } else { 14000.0 };
        let img = grainy(120, 100, 400.0, true, tones);
        let left = |shadows: f32| {
            let p = NoiseReduction {
                grain: 50.0,
                shadows,
                ..FULL
            };
            let out = Denoise::new(&p, 3200.0).unwrap().apply(&img);
            [0..40, 80..120].map(|x| spread(&out, x, luma))
        };
        let [even, dark, light] = [0.0, 80.0, -80.0].map(left);
        assert!(dark[0] < even[0] && dark[1] > even[1], "{dark:?} {even:?}");
        assert!(
            light[0] > even[0] && light[1] < even[1],
            "{light:?} {even:?}"
        );
    }

    /// Wherever the bands and squares fall, a pixel comes out the same; and from a part of the
    /// picture with [`Denoise::margin`] around it, as tiles are made.
    #[test]
    fn bands_and_parts_match_the_whole() {
        let img = grainy(SQUARE + 90, 230, 600.0, false, |x| 3000.0 + 15.0 * x as f32);
        let p = NoiseReduction {
            grain_size: 40.0,
            color_size: 80.0,
            shadows: 30.0,
            ..FULL
        };
        let d = Denoise::new(&p, 6300.0).unwrap();
        assert_eq!(d.bands(), MAX_BANDS);
        let whole = d.apply(&img);
        for rows in [1, 7, 64] {
            TEST_BAND_ROWS.set(Some(rows));
            assert!(d.apply(&img) == whole, "{rows}");
        }
        TEST_BAND_ROWS.set(None);
        let (m, w) = (d.margin(), img.width);
        let (y0, y1) = (m + 5, m + 25);
        let part =
            Image::from_interleaved(w, img.data[(y0 - m) * w * 3..(y1 + m) * w * 3].to_vec());
        let part = d.apply(&part);
        assert!(part.data[m * w * 3..][..(y1 - y0) * w * 3] == whole.data[y0 * w * 3..y1 * w * 3]);
    }

    /// The same grain on the film, scanned at two resolutions, fades about alike.
    #[test]
    fn sizes_are_on_the_film() {
        let fine = grainy(240, 200, 700.0, true, |_| 8000.0);
        let coarse = fine.downscale_to(120, 100);
        let p = NoiseReduction {
            grain_size: 30.0,
            ..FULL
        };
        let fade = |img: &Image, dpi: f64| Denoise::new(&p, dpi).unwrap().apply(img);
        let a = fade(&fine, 6400.0).downscale_to(120, 100);
        let b = fade(&coarse, 3200.0);
        let [before, a, b] = [&coarse, &a, &b].map(|i| spread(i, 0..120, luma));
        assert!(a < 0.6 * before && b < 0.6 * before, "{before} {a} {b}");
    }
}
