//! Flexdrum's own sharpener for the Print and Flat engines, next to the FlexColor port
//! ([`super::ClassicSharpen`]), which stays the classic engine's only sharpener.
//!
//! An unsharp mask on luminance in linear light. The radius is in microns on the film, so one
//! setting looks alike at any resolution and in any view. The grain limit is a share of the local
//! brightness (contrast, not levels): detail below it is cored away smoothly, so fine grain stays
//! as it was in highlights and shadows alike while edges sharpen.

use serde::{Deserialize, Serialize};

use crate::helpers::{
    BLOCK, Pages, gaussian_blur_exact, gaussian_reach, interpolate, look_up, luminance_709, round14,
};
use crate::icc::Tone;
use crate::image::Image;
use crate::pipeline::Engine;

/// Resolution read for a render whose scan resolution is unknown (0).
pub(crate) const ASSUMED_DPI: f64 = 3200.0;

/// Linear light added under luminance before taking ratios, so near-black pixels take the
/// change partly as an offset rather than a huge gain on their noise.
const FLOOR: f32 = 1.0 / 256.0;

/// Steps of the encoding table, over the square root of linear light.
const ENCODE_STEPS: usize = 4096;

/// A setting's modern sharpening, in slider units. Stored under `FlexdrumSharpen`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModernSharpening {
    /// Percent of the detail added back; 0 is off.
    #[serde(rename = "Amount")]
    pub amount: f32,
    /// Gaussian sigma in microns on the film.
    #[serde(rename = "Radius")]
    pub radius_um: f32,
    /// Percent of local brightness below which detail is left alone; 0 sharpens everything.
    #[serde(rename = "GrainLimit")]
    pub grain_limit: f32,
}

impl ModernSharpening {
    /// Off, with the radius and grain limit a user starts from.
    pub const DEFAULT: ModernSharpening = ModernSharpening {
        amount: 0.0,
        radius_um: 8.0,
        grain_limit: 2.0,
    };

    /// The blur's sigma in pixels for a render at `dpi` (0 reads as [`ASSUMED_DPI`]).
    pub fn sigma_px(&self, dpi: f64) -> f32 {
        let dpi = if dpi > 0.0 { dpi } else { ASSUMED_DPI };
        (f64::from(self.radius_um.max(0.0)) * dpi / 25_400.0) as f32
    }
}

/// [`ModernSharpening`] built for one render: tables and the blur size in pixels.
pub struct ModernSharpen {
    amount: f32,
    sigma: f32,
    grain: f32,
    decode: Vec<f32>,
    encode: Vec<f32>,
}

impl ModernSharpen {
    /// For pixels at `dpi` (the scan's resolution times the render's scale). None when it would
    /// change nothing: no amount, or a radius under a third of a pixel.
    pub fn new(p: &ModernSharpening, dpi: f64) -> Option<ModernSharpen> {
        let sigma = p.sigma_px(dpi);
        if p.amount <= 0.0 || !sigma.is_finite() || sigma < 1.0 / 3.0 {
            return None;
        }
        Some(ModernSharpen {
            amount: p.amount / 100.0,
            sigma,
            grain: p.grain_limit.max(0.0) / 100.0,
            decode: (0..16384)
                .map(|v| Tone::Srgb.to_linear(f64::from(v) / 16383.0) as f32)
                .collect(),
            encode: (0..=ENCODE_STEPS)
                .map(|i| {
                    let t = i as f64 / ENCODE_STEPS as f64;
                    (Tone::Srgb.from_linear(t * t) * 16383.0) as f32
                })
                .collect(),
        })
    }

    /// Rows of context the filter reads above and below each row.
    pub fn margin(&self) -> usize {
        gaussian_reach(self.sigma)
    }

    /// Sharpens a developed image (14-bit, sRGB-encoded). Edges are clamped, so a band rendered
    /// with [`ModernSharpen::margin`] rows of context matches the whole image.
    pub fn apply(&self, img: &Image) -> Image {
        let (w, h) = (img.width, img.height);
        let lin = |px: &[u16; 3]| px.map(|v| self.decode[usize::from(v.min(16383))]);
        let pixels = img.data.as_chunks::<3>().0;
        let luma = Pages::fill(w, h, |y, row| {
            for (l, px) in row.iter_mut().zip(&pixels[y * w..]) {
                *l = luminance_709(lin(px));
            }
        });
        let blur = gaussian_blur_exact(&luma, w, h, self.sigma);
        let mut out = Image::new(w, h);
        crate::pipeline::par_bands(&mut out, crate::pipeline::band_rows(w, h), |y0, band| {
            for (i, d) in (0..).zip(band.as_chunks_mut::<3>().0.chunks_mut(BLOCK)) {
                let at = y0 * w + i * BLOCK;
                let at = at..at + d.len();
                self.block(&luma[at.clone()], &blur[at.clone()], &pixels[at], d);
            }
        });
        out
    }

    /// A block of pixels from their luminance, its blur and their developed values.
    fn block(&self, luma: &[f32], blur: &[f32], src: &[[u16; 3]], dst: &mut [[u16; 3]]) {
        let mut ratio = [0.0f32; BLOCK];
        for ((ratio, l), b) in ratio.iter_mut().zip(luma).zip(blur) {
            let detail = l - b;
            let gain = if self.grain > 0.0 {
                // Half strength at the limit, a tenth at 0.6 of it, 0.94 at twice it.
                let c2 = (detail / (b + FLOOR)).powi(2);
                let t2 = self.grain * self.grain;
                c2 * c2 / (c2 * c2 + t2 * t2)
            } else {
                1.0
            };
            // Luminance moves by `delta` exactly; color scales with it above the floor.
            let delta = self.amount * detail * gain;
            *ratio = ((l + delta).max(-FLOOR) + FLOOR) / (l + FLOOR);
        }
        let (mut v, mut e) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        for c in 0..3 {
            look_up(&self.decode, src, c, &mut v);
            // The encoding table is spaced evenly in the square root of linear light.
            for (v, ratio) in v.iter_mut().zip(&ratio) {
                let l = (*v + FLOOR) * ratio - FLOOR;
                *v = l.clamp(0.0, 1.0).sqrt() * ENCODE_STEPS as f32;
            }
            interpolate(&self.encode, &v, src.len(), &mut e);
            for (d, &e) in dst.iter_mut().zip(&e) {
                d[c] = round14(e);
            }
        }
    }
}

/// An engine followed by the modern sharpener.
pub struct Sharpened {
    inner: Box<dyn Engine>,
    sharpen: ModernSharpen,
}

impl Sharpened {
    pub fn new(inner: Box<dyn Engine>, sharpen: ModernSharpen) -> Sharpened {
        Sharpened { inner, sharpen }
    }
}

impl Engine for Sharpened {
    fn render(&self, linear: &Image) -> Image {
        self.sharpen.apply(&self.inner.render(linear))
    }

    fn grayscale(&self) -> bool {
        self.inner.grayscale()
    }

    fn margin(&self) -> usize {
        self.inner.margin() + self.sharpen.margin()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(amount: f32, grain: f32) -> ModernSharpening {
        ModernSharpening {
            amount,
            radius_um: 8.0,
            grain_limit: grain,
        }
    }

    impl ModernSharpen {
        /// 14-bit sRGB-encoded value of linear light `l`, worked out on its own.
        fn encode(&self, l: f32) -> u16 {
            let x = l.clamp(0.0, 1.0).sqrt() * ENCODE_STEPS as f32;
            let i = (x as usize).min(ENCODE_STEPS - 1);
            let e = self.encode[i] + (self.encode[i + 1] - self.encode[i]) * (x - i as f32);
            e.round().clamp(0.0, 16383.0) as u16
        }
    }

    /// The blocks give what each pixel worked out on its own gives.
    #[test]
    fn blocks_match_each_pixel() {
        let (w, h) = (311, 9);
        let img = crate::pipeline::tests::noisy(w, h);
        let pixels = img.data.as_chunks::<3>().0;
        for grain in [0.0, 5.0] {
            for amount in [80.0, 400.0] {
                let s = ModernSharpen::new(&on(amount, grain), 6000.0).unwrap();
                let lin = |px: &[u16; 3]| px.map(|v| s.decode[usize::from(v)]);
                let luma: Vec<f32> = pixels.iter().map(|px| luminance_709(lin(px))).collect();
                let blur = gaussian_blur_exact(&luma, w, h, s.sigma);
                let one = |((px, &l), &b): ((&[u16; 3], &f32), &f32)| {
                    let detail = l - b;
                    let gain = if s.grain > 0.0 {
                        let c2 = (detail / (b + FLOOR)).powi(2);
                        let t2 = s.grain * s.grain;
                        c2 * c2 / (c2 * c2 + t2 * t2)
                    } else {
                        1.0
                    };
                    let delta = s.amount * detail * gain;
                    let ratio = ((l + delta).max(-FLOOR) + FLOOR) / (l + FLOOR);
                    lin(px).map(|v| s.encode((v + FLOOR) * ratio - FLOOR))
                };
                let want: Vec<_> = pixels.iter().zip(&luma).zip(&*blur).map(one).collect();
                let got = s.apply(&img);
                assert!(got.data.as_chunks::<3>().0 == want, "{amount} {grain}");
            }
        }
    }

    /// A vertical step edge, gray, from `lo` to `hi` (14-bit).
    fn edge(w: usize, h: usize, lo: u16, hi: u16) -> Image {
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let v = if x < w / 2 { lo } else { hi };
                img.data[(y * w + x) * 3..][..3].fill(v);
            }
        }
        img
    }

    #[test]
    fn radius_follows_the_film_not_the_pixels() {
        let p = on(100.0, 0.0);
        assert!((p.sigma_px(3175.0) - 1.0).abs() < 1e-3);
        assert!((p.sigma_px(6350.0) - 2.0).abs() < 1e-3);
        assert_eq!(p.sigma_px(0.0), p.sigma_px(ASSUMED_DPI));
        assert!(
            ModernSharpen::new(&on(0.0, 0.0), 3200.0).is_none(),
            "no amount"
        );
        assert!(
            ModernSharpen::new(&p, 300.0).is_none(),
            "under a third of a pixel"
        );
    }

    #[test]
    fn an_edge_overshoots_on_both_sides_and_flat_areas_stay() {
        let img = edge(40, 8, 4000, 12000);
        let s = ModernSharpen::new(&on(100.0, 0.0), 3175.0).unwrap();
        let out = s.apply(&img);
        let at = |x: usize| out.data[(4 * 40 + x) * 3];
        assert!(at(19) < 4000, "dark side undershoots: {}", at(19));
        assert!(at(20) > 12000, "bright side overshoots: {}", at(20));
        assert_eq!(at(2), 4000);
        assert_eq!(at(37), 12000);
        // Gray stays gray.
        assert!(
            out.data
                .as_chunks::<3>()
                .0
                .iter()
                .all(|p| p[0] == p[1] && p[1] == p[2])
        );
    }

    #[test]
    fn grain_limit_spares_small_detail_but_not_edges() {
        // A 1 % ripple (grain) is cored away; the edge still sharpens.
        let (w, h) = (40, 8);
        let mut img = edge(w, h, 8000, 8000);
        for x in 0..w / 2 {
            let v = if x % 2 == 0 { 8040 } else { 7960 };
            for y in 0..h {
                img.data[(y * w + x) * 3..][..3].fill(v);
            }
        }
        for x in w / 2..w {
            for y in 0..h {
                img.data[(y * w + x) * 3..][..3].fill(14000);
            }
        }
        let plain = ModernSharpen::new(&on(200.0, 0.0), 3175.0)
            .unwrap()
            .apply(&img);
        let cored = ModernSharpen::new(&on(200.0, 5.0), 3175.0)
            .unwrap()
            .apply(&img);
        let ripple = |im: &Image| {
            (2..12)
                .map(|x| {
                    (i32::from(im.data[(4 * w + x) * 3]) - i32::from(img.data[(4 * w + x) * 3]))
                        .abs()
                })
                .max()
                .unwrap()
        };
        assert!(ripple(&plain) > 20, "{}", ripple(&plain));
        assert!(ripple(&cored) <= 2, "{}", ripple(&cored));
        let at = |im: &Image| im.data[(4 * w + w / 2) * 3];
        assert!(
            at(&cored) > 14000 + 100,
            "edge still sharpens: {}",
            at(&cored)
        );
    }

    #[test]
    fn colors_keep_their_hue() {
        let mut img = edge(30, 6, 0, 0);
        for (i, px) in img.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            *px = if i % 30 < 15 {
                [9000, 4000, 2000]
            } else {
                [12000, 6000, 3000]
            };
        }
        let out = ModernSharpen::new(&on(150.0, 0.0), 3175.0)
            .unwrap()
            .apply(&img);
        let s = ModernSharpen::new(&on(150.0, 0.0), 3175.0).unwrap();
        let px = out.data.as_chunks::<3>().0[3 * 30 + 15];
        let l = px.map(|v| s.decode[usize::from(v)]);
        let src = [12000u16, 6000, 3000].map(|v| s.decode[usize::from(v)]);
        // Ratios between channels are close to the source's.
        let ratio = |p: [f32; 3]| (p[0] / p[1], p[1] / p[2]);
        let (a, b) = (ratio(l), ratio(src));
        assert!(
            (a.0 - b.0).abs() / b.0 < 0.05 && (a.1 - b.1).abs() / b.1 < 0.05,
            "{a:?} {b:?}"
        );
    }

    /// Time to sharpen a 7992 x 7992 (6x6 at 3200 dpi) image: `cargo test -p flexdrum-imaging
    /// --lib modern_sharpen_time -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn modern_sharpen_time() {
        let n = 7992;
        let mut img = Image::new(n, n);
        for (i, v) in img.data.iter_mut().enumerate() {
            *v = ((i * 2_654_435_761) % 16384) as u16;
        }
        for radius_um in [8.0, 20.0] {
            let s = ModernSharpen::new(
                &ModernSharpening {
                    amount: 100.0,
                    radius_um,
                    grain_limit: 2.0,
                },
                3200.0,
            )
            .unwrap();
            let t = std::time::Instant::now();
            std::hint::black_box(s.apply(&img));
            eprintln!(
                "{radius_um} um (sigma {:.2} px): {:.2} s",
                s.sigma,
                t.elapsed().as_secs_f64()
            );
        }
    }

    #[test]
    fn encode_round_trips_every_level() {
        let s = ModernSharpen::new(&on(100.0, 0.0), 3200.0).unwrap();
        for v in (0..16384u16).step_by(7) {
            let back = s.encode(s.decode[usize::from(v)]);
            assert!(back.abs_diff(v) <= 1, "{v} -> {back}");
        }
    }
}
