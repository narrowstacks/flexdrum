//! A density-domain negative conversion, the approach used by current tools (Negative Lab Pro,
//! NegPy, darktable's negadoctor): divide out the film base, take log density, normalize each
//! channel between its thinnest and densest image areas, then apply a print curve.
//!
//! This is an independent implementation of that general method, not a port of any of them.
//! `Flat` output keeps the normalized density as is: a low-contrast, unclipped positive meant as
//! the starting point for editing elsewhere.

use serde::{Deserialize, Serialize};

use crate::color::GrayMix;
use crate::image::Image;
use crate::pipeline::Engine;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum NegOutput {
    /// Normalized density with headroom at both ends; nothing clips.
    Flat,
    /// Photographic-paper-like S curve. `contrast` around 1.0 to 2.5.
    Print { contrast: f32 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NegativeParams {
    /// Film base (clear, unexposed film) transmittance per channel, 0..1 of full scale.
    #[serde(rename = "Base")]
    pub base: [f32; 3],
    /// Density per channel that maps to positive black (densest negative areas).
    #[serde(rename = "DensityMax")]
    pub d_max: [f32; 3],
    /// Density per channel that maps to positive white (thinnest image areas).
    #[serde(rename = "DensityMin")]
    pub d_min: [f32; 3],
    #[serde(rename = "Output")]
    pub output: NegOutput,
    /// Exposure in stops (shifts all densities).
    #[serde(rename = "Exposure", default)]
    pub exposure: f32,
    /// White balance as density offsets per channel (positive = less of that channel).
    #[serde(rename = "Balance", default)]
    pub balance: [f32; 3],
}

const LOG2_10: f32 = std::f32::consts::LOG2_10;

/// Film gamma (density per log10 exposure) assumed when a density range is turned back into scene
/// stops for linear output: typical of color negative film. Inferred, not measured per film.
pub const FILM_GAMMA: f32 = 0.6;

fn density(v: u16, base: f32) -> f32 {
    let t = (f32::from(v).max(1.0) / 16383.0).min(base);
    (base / t).log10()
}

fn percentile(sorted: &[f32], p: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let i = ((sorted.len() - 1) as f32 * p / 100.0).round() as usize;
    sorted[i.min(sorted.len() - 1)]
}

impl NegativeParams {
    /// Fits base and per-channel density range from a linear preview of the frame.
    /// `base` overrides the estimate (e.g. sampled from the rebate between frames).
    /// `clip` is the percentage of image pixels allowed past each end (at least 0.05 %).
    pub fn analyze(
        preview: &Image,
        base: Option<[f32; 3]>,
        output: NegOutput,
        clip: f32,
    ) -> NegativeParams {
        let mut chans: [Vec<u16>; 3] = Default::default();
        for px in preview.data.chunks_exact(3) {
            for c in 0..3 {
                chans[c].push(px[c]);
            }
        }
        // Film base: the clearest part of the negative. The 99.9th percentile ignores dust holes.
        let base = base.unwrap_or_else(|| {
            std::array::from_fn(|c| {
                let mut v = chans[c].clone();
                v.sort_unstable();
                let i = ((v.len().max(1) - 1) as f32 * 0.999) as usize;
                (f32::from(*v.get(i).unwrap_or(&16383)) / 16383.0).max(1e-4)
            })
        });
        // Range fit on image pixels only: the rebate and other clear film (density near 0 in every
        // channel) would pin all three black points to the base and leave the shadows unbalanced.
        let dens: Vec<[f32; 3]> = preview
            .data
            .chunks_exact(3)
            .map(|px| std::array::from_fn(|c| density(px[c], base[c])))
            .collect();
        let image: Vec<&[f32; 3]> = dens
            .iter()
            .filter(|d| d.iter().any(|v| *v > 0.06))
            .collect();
        let pool: Vec<&[f32; 3]> = if image.len() * 10 > dens.len() {
            image
        } else {
            dens.iter().collect()
        };
        let clip = clip.max(0.05);
        let mut d_min = [0.0; 3];
        let mut d_max = [0.0; 3];
        for c in 0..3 {
            let mut d: Vec<f32> = pool.iter().map(|v| v[c]).collect();
            d.sort_by(f32::total_cmp);
            d_min[c] = percentile(&d, clip);
            d_max[c] = percentile(&d, 100.0 - clip).max(d_min[c] + 0.05);
        }
        NegativeParams {
            base,
            d_min,
            d_max,
            output,
            exposure: 0.0,
            balance: [0.0; 3],
        }
    }

    /// Balance offsets that make a patch with mean linear values `patch` come out neutral:
    /// green keeps its offset and red and blue move to land at green's place in their ranges.
    /// The Print curve and Flat output are the same function of that place in every channel, so
    /// equal places give equal output.
    pub fn neutral_balance(&self, patch: [f32; 3]) -> [f32; 3] {
        let e = self.exposure / LOG2_10;
        let d: [f32; 3] = std::array::from_fn(|c| {
            density(patch[c].round().clamp(0.0, 16383.0) as u16, self.base[c])
        });
        let place =
            |c: usize, bal: f32| (d[c] + e - bal - self.d_min[c]) / (self.d_max[c] - self.d_min[c]);
        let n = place(1, self.balance[1]);
        std::array::from_fn(|c| {
            if c == 1 {
                self.balance[1]
            } else {
                d[c] + e - self.d_min[c] - n * (self.d_max[c] - self.d_min[c])
            }
        })
    }

    /// Where a linear sample of channel c sits in the channel's density range, after exposure and
    /// balance: 0 at the thinnest image areas (positive black), 1 at the densest (positive white).
    fn place(&self, v: u16, c: usize) -> f32 {
        let d = density(v, self.base[c]) + self.exposure / LOG2_10 - self.balance[c];
        // Thin negative (low density) = dark positive.
        (d - self.d_min[c]) / (self.d_max[c] - self.d_min[c])
    }

    /// Scene range in stops between the thinnest and densest image areas: the mean density range
    /// over [`FILM_GAMMA`], kept within 4 to 14 stops.
    pub fn scene_stops(&self) -> f32 {
        let range = (0..3).map(|c| self.d_max[c] - self.d_min[c]).sum::<f32>() / 3.0;
        (range / FILM_GAMMA * LOG2_10).clamp(4.0, 14.0)
    }

    /// Scene-linear positive for a linear sample of channel c, before any output curve: 1.0 at the
    /// densest image areas (positive white), `2^-stops` at the thinnest, and continuing past both
    /// ends instead of clipping. The same `stops` for every channel keeps balanced neutrals
    /// neutral; use [`NegativeParams::scene_stops`].
    pub fn linear_positive(&self, v: u16, c: usize, stops: f32) -> f32 {
        (stops * (self.place(v, c) - 1.0)).exp2()
    }

    /// Positive value 0..1 for a linear sample of channel c.
    fn positive(&self, v: u16, c: usize) -> f32 {
        let n = self.place(v, c);
        match self.output {
            NegOutput::Flat => 0.04 + 0.92 * n.clamp(-0.04 / 0.92, 1.0 + 0.04 / 0.92),
            NegOutput::Print { contrast } => {
                let k = contrast.max(0.1) * 2.5;
                let s = |x: f32| (k * (x - 0.5)).tanh();
                (0.5 + 0.5 * s(n) / s(1.0)).clamp(0.0, 1.0)
            }
        }
    }
}

pub struct Modern {
    params: NegativeParams,
    luts: [Vec<u16>; 3],
    /// Gray output, and how it is mixed from the three channels.
    gray: Option<GrayMix>,
}

impl Modern {
    pub fn new(params: NegativeParams, gray: Option<GrayMix>) -> Modern {
        let luts = std::array::from_fn(|c| {
            (0..16384u16)
                .map(|v| {
                    (params.positive(v, c) * 16383.0)
                        .round()
                        .clamp(0.0, 16383.0) as u16
                })
                .collect()
        });
        Modern { params, luts, gray }
    }

    pub fn params(&self) -> &NegativeParams {
        &self.params
    }
}

impl Engine for Modern {
    fn render(&self, linear: &Image) -> Image {
        let mut out = Image::new(linear.width, linear.height);
        for (s, d) in linear
            .data
            .chunks_exact(3)
            .zip(out.data.chunks_exact_mut(3))
        {
            for c in 0..3 {
                d[c] = self.luts[c][usize::from(s[c].min(16383))];
            }
            if let Some(mix) = self.gray {
                let g = mix.apply(d);
                d.fill(g);
            }
        }
        out
    }

    fn grayscale(&self) -> bool {
        self.gray.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic color negative: orange base, scene luminance s in 0..1 recorded as density.
    fn negative() -> Image {
        let base = [0.80f32, 0.55, 0.30];
        let gamma = [0.60f32, 0.65, 0.70];
        let mut img = Image::new(100, 1);
        for x in 0..100 {
            let scene_log = (x as f32 / 99.0) * 2.0; // 2 log units of scene range
            for c in 0..3 {
                let d = 0.1 + gamma[c] * scene_log;
                img.data[x * 3 + c] = (base[c] * 10f32.powf(-d) * 16383.0) as u16;
            }
        }
        img
    }

    #[test]
    fn neutral_scene_comes_out_neutral_and_ordered() {
        let neg = negative();
        // Known base, as if sampled from the rebate (this synthetic strip has no rebate).
        let p = NegativeParams::analyze(&neg, Some([0.80, 0.55, 0.30]), NegOutput::Flat, 0.0);
        let out = Modern::new(p, None).render(&neg);
        let px: Vec<[u16; 3]> = (0..100).map(|x| out.pixel(x, 0)).collect();
        assert!(px[0][1] < px[99][1], "brighter scene must be brighter");
        for p in &px[5..95] {
            let (mn, mx) = (
                *p.iter().min().unwrap() as i32,
                *p.iter().max().unwrap() as i32,
            );
            assert!(mx - mn < 400, "cast {p:?}");
        }
        // Flat keeps headroom.
        assert!(px[0][1] > 300 && px[99][1] < 16083);
    }

    #[test]
    fn neutral_balance_neutralizes_a_gray_patch() {
        let neg = negative();
        let mut p = NegativeParams::analyze(
            &neg,
            Some([0.80, 0.55, 0.30]),
            NegOutput::Print { contrast: 1.2 },
            0.0,
        );
        // A cast: the patch comes out colored before.
        p.balance = [0.08, 0.02, -0.06];
        let patch = neg.pixel(40, 0).map(f32::from);
        p.balance = p.neutral_balance(patch);
        assert_eq!(p.balance[1], 0.02, "green keeps its offset");
        let out = Modern::new(p, None).render(&neg).pixel(40, 0);
        let (mn, mx) = (*out.iter().min().unwrap(), *out.iter().max().unwrap());
        assert!(mx - mn <= 40, "still a cast: {out:?}");
    }

    #[test]
    fn linear_positive_is_scene_linear_and_neutral() {
        let neg = negative();
        let p = NegativeParams::analyze(&neg, Some([0.80, 0.55, 0.30]), NegOutput::Flat, 0.0);
        let stops = p.scene_stops();
        assert!((4.0..=14.0).contains(&stops), "{stops}");
        let lin = |x: usize| -> [f32; 3] {
            let px = neg.pixel(x, 0);
            std::array::from_fn(|c| p.linear_positive(px[c], c, stops))
        };
        // Densest image area is white, the thinnest about `stops` below it.
        let (dark, bright) = (lin(0), lin(99));
        for c in 0..3 {
            assert!((bright[c] - 1.0).abs() < 0.05, "{bright:?}");
            assert!((dark[c].log2() + stops).abs() < 0.3, "{dark:?}");
        }
        // Equal scene steps give equal stops, and neutrals stay neutral.
        let mid = lin(50);
        let logs = mid.map(f32::log2);
        let spread = logs.iter().fold(f32::MIN, |m, v| m.max(*v))
            - logs.iter().fold(f32::MAX, |m, v| m.min(*v));
        assert!(spread < 0.15, "{mid:?}");
        let step = (mid[1] / bright[1]).log2() + stops * 49.0 / 99.0;
        assert!(step.abs() < 0.3, "{step} {stops} {mid:?} {bright:?}");
    }
}
