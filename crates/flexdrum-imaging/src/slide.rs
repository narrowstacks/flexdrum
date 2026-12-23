//! A modern slide (positive) engine: white balance and exposure in linear light, then a tone
//! curve on the max-RGB norm (docs/roadmap/modern-slide-engine.md).
//!
//! Per pixel, on the scanner's linear data:
//!
//! 1. subtract a per-channel black (flare and the film's Dmax);
//! 2. faded-dye restoration, when asked for: a per-channel power about the channel's white,
//!    which in density is a factor, so a dye that lost part of its density gets it back;
//! 3. divide by a per-channel white (the fit's white point and balance), then the user's balance
//!    and exposure: white balance in the scanner's own linear RGB, as raw converters do it in
//!    camera RGB;
//! 4. saturation about a luminance estimate, in linear light;
//! 5. the tone curve, applied to the largest channel with the channels' ratios kept: scaling the
//!    three channels by one factor keeps chromaticity in any linear space, and since the largest
//!    channel lands under white, no channel clips. Only the last tenth below white moves toward
//!    neutral (a path to white);
//! 6. encoding as the classic engine's output (gamma 2.0, scanner RGB), so the scanner's input
//!    profile describes it like a classic develop.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::color::GrayMix;
use crate::helpers::{BLOCK, interpolate, look_up, percentile, round14};
use crate::image::Image;
use crate::negative::NegOutput;
use crate::pipeline::{Engine, band_rows, par_bands};
use crate::print_tone::PrintTone;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlideParams {
    /// Linear level per channel, 0..1 of full scale, that maps to black.
    #[serde(rename = "Black")]
    pub black: [f32; 3],
    /// Linear level per channel above `black` that maps to white: the fit's white point and
    /// white balance together.
    #[serde(rename = "White")]
    pub white: [f32; 3],
    /// Print: contrast about mid gray and a soft shoulder. Flat: linear, unclipped.
    #[serde(rename = "Output")]
    pub output: NegOutput,
    /// Exposure in stops.
    #[serde(rename = "Exposure", default)]
    pub exposure: f32,
    /// White balance on top of the fit, as density offsets per channel (positive = less of that
    /// channel), like the negative engines' balance.
    #[serde(rename = "Balance", default)]
    pub balance: [f32; 3],
    /// Saturation factor in linear light: 1 keeps the film's colors.
    #[serde(rename = "Saturation", default = "one")]
    pub saturation: f32,
    /// The Print engine's tone sliders; Flat ignores them.
    #[serde(
        rename = "Tone",
        default,
        skip_serializing_if = "PrintTone::is_neutral"
    )]
    pub tone: PrintTone,
    /// Faded-dye restoration: the fit's per-channel correction and how much of it applies.
    #[serde(rename = "Fade", default)]
    pub fade: Fade,
}

/// Faded-dye restoration (docs/roadmap/modern-slide-engine.md, phase 2). A dye that fades loses
/// a share of its density everywhere, so in transmission the channel becomes a power of what it
/// was: `t_faded = t^k` about the channel's white. Raising it to `1/k` gives the density back.
/// The fit finds `k` per channel from how deep its shadows reach: in most scenes the darkest
/// areas are near neutral, so a channel whose shadows are much thinner than the deepest
/// channel's has faded. Scene color still moves the fit by up to about 0.15, so the
/// restoration is the user's choice, not automatic.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fade {
    /// How much of the restoration applies: 0 none, 1 all of it.
    #[serde(rename = "Restore", default)]
    pub restore: f32,
    /// The full restoration per channel, as a power (1 = the channel did not fade).
    #[serde(rename = "Gamma")]
    pub gamma: [f32; 3],
    /// Black-subtracted linear level per channel the power pivots about (the channel's white).
    #[serde(rename = "Pivot")]
    pub pivot: [f32; 3],
}

impl Default for Fade {
    fn default() -> Fade {
        Fade {
            restore: 0.0,
            gamma: [1.0; 3],
            pivot: [1.0; 3],
        }
    }
}

impl Fade {
    /// Fits the restoration to linear pixels above a black common to all channels, applying
    /// `restore` of it. A channel's depth is its density at its darkest few percent, about its
    /// white; the deepest channel is the reference, and each other channel gets the power that
    /// takes its shadows as deep.
    fn analyze(x: &[[f32; 3]], restore: f32) -> Fade {
        let pivot: [f32; 3] = std::array::from_fn(|c| {
            let mut v: Vec<f32> = x.iter().map(|p| p[c]).collect();
            percentile(&mut v, 0.997).unwrap_or(1.0).max(1e-6)
        });
        let depth: [f32; 3] = std::array::from_fn(|c| {
            let mut v: Vec<f32> = x.iter().map(|p| p[c]).collect();
            let dark = percentile(&mut v, FADE_SHADOW)
                .unwrap_or(pivot[c])
                .max(1e-6);
            (pivot[c] / dark).log10().max(MIN_FADE_DEPTH)
        });
        let deepest = depth.iter().copied().fold(0.0, f32::max);
        Fade {
            restore: restore.clamp(0.0, 1.0),
            gamma: depth.map(|d| (deepest / d).clamp(1.0, MAX_FADE_GAMMA)),
            pivot,
        }
    }

    /// The power applied to channel `c`: the full restoration scaled by `restore`.
    fn power(&self, c: usize) -> f32 {
        1.0 + self.restore * (self.gamma[c] - 1.0)
    }

    /// Restores one black-subtracted linear value of channel `c`.
    fn apply(&self, c: usize, v: f32) -> f32 {
        let g = self.power(c);
        if g == 1.0 || v <= 0.0 {
            return v.max(0.0);
        }
        let p = self.pivot[c];
        p * (v / p).powf(g)
    }

    /// The strongest restoration of any channel at full strength: above about 1.15 the slide
    /// looks faded.
    pub fn strongest(&self) -> f32 {
        self.gamma.iter().copied().fold(1.0, f32::max)
    }
}

fn one() -> f32 {
    1.0
}

/// Scene mid gray, which the Print contrast pivots about.
const MID_GRAY: f32 = 0.18;
/// Where the Print shoulder starts: below it the curve is the contrast power alone.
const KNEE: f32 = 0.8;
/// Where the path to white starts, as a fraction of white.
const PATH_TO_WHITE: f32 = 0.9;
/// Largest normalized value the tone table covers (6 stops over white).
const NORM_MAX: f32 = 64.0;
/// Entries in the tone table, spaced evenly in the square root of the norm.
const TONE_STEPS: usize = 4096;
/// Largest automatic white balance correction, stops either way.
const MAX_AUTO_BALANCE_STOPS: f32 = 0.75;
/// Samples at or above this are clipped by the sensor (clear film, open light) and left out of
/// the fit.
const CLIPPED: u16 = 16300;
/// Share of samples the Flat output lets clip.
const FLAT_CLIP_SHARE: f64 = 1e-4;
/// The percentile each channel's shadow depth is read at for the fade fit: in the shadows, above
/// the noise at the very bottom.
const FADE_SHADOW: f32 = 0.02;
/// Share of the common black level the fade fit takes as flare.
const FADE_FLARE: f32 = 0.5;
/// Least shadow depth (density) the fade fit divides by.
const MIN_FADE_DEPTH: f32 = 0.2;
/// Strongest faded-dye restoration: a channel that kept 40 % of its density.
const MAX_FADE_GAMMA: f32 = 2.5;

impl SlideParams {
    /// Fits black, white and balance to a slide's pixels (`negative::pixels` of a downscaled scan,
    /// or of the pictures on it), with `restore` of the faded-dye restoration (0 for none).
    /// `gray` films are not balanced or restored. Print puts the white at the 99.5th percentile of the
    /// balanced maximum channel, so the brightest half percent rolls into the shoulder; Flat raises
    /// it until at most 0.01 % of samples clip.
    pub fn analyze(
        pixels: &[[u16; 3]],
        output: NegOutput,
        gray: bool,
        restore: f32,
    ) -> SlideParams {
        let px: Vec<[f32; 3]> = pixels
            .iter()
            .filter(|p| p.iter().all(|&v| v < CLIPPED))
            .map(|p| p.map(|v| f32::from(v) / 16383.0))
            .collect();
        if px.len() < 16 {
            return SlideParams::identity(output);
        }
        let mut black: [f32; 3] = std::array::from_fn(|c| {
            let mut v: Vec<f32> = px.iter().map(|p| p[c]).collect();
            0.8 * percentile(&mut v, 0.001).unwrap_or(0.0)
        });
        let fade = if gray {
            Fade::default()
        } else {
            // A faded dye lifts its channel's Dmax: the restoration works above one black for
            // all channels, not each channel's own darkest value. The fit reads shadow depths
            // above a share of it, a flare estimate: the rest of the deepest channel's black is
            // its own Dmax, which counts.
            let common = black.iter().copied().fold(f32::MAX, f32::min);
            let flare = FADE_FLARE * common;
            let x: Vec<[f32; 3]> = px
                .iter()
                .map(|p| p.map(|v| (v - flare).max(1e-6)))
                .collect();
            let fade = Fade::analyze(&x, restore);
            let r = fade.restore;
            black = black.map(|b| b + r * (common - b));
            fade
        };
        let x: Vec<[f32; 3]> = px
            .iter()
            .map(|p| std::array::from_fn(|c| (p[c] - black[c]).max(1e-6)))
            .collect();
        let x: Vec<[f32; 3]> = x
            .iter()
            .map(|p| std::array::from_fn(|c| fade.apply(c, p[c]).max(1e-6)))
            .collect();
        let ratio = if gray { [1.0; 3] } else { balance_estimate(&x) };
        let mut m: Vec<f32> = x
            .iter()
            .map(|p| (0..3).map(|c| p[c] / ratio[c]).fold(0.0, f32::max))
            .collect();
        let q = match output {
            NegOutput::Flat => 1.0 - FLAT_CLIP_SHARE as f32,
            NegOutput::Print { .. } => 0.995,
        };
        let w = percentile(&mut m, q).unwrap_or(1.0).max(1e-3);
        SlideParams {
            black,
            white: ratio.map(|r| w * r),
            output,
            exposure: 0.0,
            balance: [0.0; 3],
            saturation: 1.0,
            tone: PrintTone::default(),
            fade,
        }
    }

    /// No black, white at full scale, no balance: the scan as it is.
    pub fn identity(output: NegOutput) -> SlideParams {
        SlideParams {
            black: [0.0; 3],
            white: [1.0; 3],
            output,
            exposure: 0.0,
            balance: [0.0; 3],
            saturation: 1.0,
            tone: PrintTone::default(),
            fade: Fade::default(),
        }
    }

    /// Balance offsets that make a patch with mean linear values `patch` (0..16383) come out
    /// neutral: green keeps its offset and red and blue move to match it.
    pub fn neutral_balance(&self, patch: [f32; 3]) -> [f32; 3] {
        let x = self.normalized_unbalanced(patch.map(|v| v / 16383.0));
        let g = x[1].max(1e-6);
        std::array::from_fn(|c| {
            if c == 1 {
                self.balance[1]
            } else {
                (x[c].max(1e-6) / g).log10() + self.balance[1]
            }
        })
    }

    /// A linear sample after black, restoration and white, before balance and exposure.
    fn normalized_unbalanced(&self, l: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|c| self.fade.apply(c, l[c] - self.black[c]) / self.white[c].max(1e-6))
    }

    /// Per channel: the gain from black-subtracted linear (0..1 of full scale) to normalized
    /// scene values, with white, balance and exposure.
    fn gains(&self) -> [f32; 3] {
        let e = self.exposure.exp2();
        std::array::from_fn(|c| e * 10f32.powf(-self.balance[c]) / self.white[c].max(1e-6))
    }

    /// The tone curve: normalized norm (1 = white) to output linear, 0..1. The tone sliders work
    /// on the square root of the norm, which is near even steps of brightness.
    fn tone(&self, m: f32) -> f32 {
        match self.output {
            NegOutput::Flat => m.min(1.0),
            NegOutput::Print { contrast } => {
                let m = if self.tone.is_neutral() {
                    m
                } else {
                    self.tone.apply(m.sqrt()).max(0.0).powi(2)
                };
                let x = MID_GRAY * (m / MID_GRAY).powf(contrast.max(0.1));
                if x <= KNEE {
                    x
                } else {
                    KNEE + (1.0 - KNEE) * ((x - KNEE) / (1.0 - KNEE)).tanh()
                }
            }
        }
    }
}

/// Per-channel ratios (green 1) that a neutral has in `x`: half a white patch (each channel's
/// 99.7th percentile), half a gray world over the midtones taken in log, capped at
/// [`MAX_AUTO_BALANCE_STOPS`]. Slide films render neutrals near neutral, so the cast this
/// removes comes from the light or from fading; a capped, blended estimate leaves deliberate
/// casts (sunsets, tungsten) mostly alone.
fn balance_estimate(x: &[[f32; 3]]) -> [f32; 3] {
    let white: [f32; 3] = std::array::from_fn(|c| {
        let mut v: Vec<f32> = x.iter().map(|p| p[c]).collect();
        percentile(&mut v, 0.997).unwrap_or(1.0).max(1e-6)
    });
    let luma = |p: &[f32; 3]| (p[0] + 2.0 * p[1] + p[2]) / 4.0;
    let mut l: Vec<f32> = x.iter().map(luma).collect();
    let lo = percentile(&mut l, 0.25).unwrap_or(0.0);
    let hi = percentile(&mut l, 0.95).unwrap_or(1.0);
    let mid: Vec<&[f32; 3]> = x.iter().filter(|p| (lo..=hi).contains(&luma(p))).collect();
    let gray: [f32; 3] = std::array::from_fn(|c| {
        let n = mid.len().max(1) as f32;
        (mid.iter().map(|p| p[c].ln()).sum::<f32>() / n).exp()
    });
    let cap = MAX_AUTO_BALANCE_STOPS * std::f32::consts::LN_2;
    std::array::from_fn(|c| {
        let log = 0.5 * (white[c] / white[1]).ln() + 0.5 * (gray[c] / gray[1]).ln();
        log.clamp(-cap, cap).exp()
    })
}

/// Renders slides with [`SlideParams`].
pub struct SlideEngine {
    params: SlideParams,
    /// Black-subtracted, normalized value per 14-bit sample and channel.
    norm: Arc<[Vec<f32>; 3]>,
    /// Output over input of the tone curve, at norms spaced evenly in their square root up to
    /// [`NORM_MAX`].
    gain: Arc<Vec<f32>>,
    /// Output linear at no light, above 0 only when Blacks lifts it. The gain holds the curve
    /// without it, and every channel gets it alike, so lifted shadows stay neutral.
    lift: f32,
    gray: Option<GrayMix>,
    curves: Option<Arc<[Vec<u16>; 3]>>,
}

impl SlideEngine {
    pub fn new(params: SlideParams, gray: Option<GrayMix>) -> SlideEngine {
        let g = params.gains();
        let norm = Arc::new(std::array::from_fn(|c| {
            (0..16384u16)
                .map(|v| {
                    params
                        .fade
                        .apply(c, f32::from(v) / 16383.0 - params.black[c])
                        * g[c]
                })
                .collect()
        }));
        let lift = params.tone(0.0);
        // The gain of a lifted curve grows without end toward no light: the first step takes the
        // second's.
        let first = usize::from(lift > 0.0);
        let gain = Arc::new(
            (0..TONE_STEPS)
                .map(|i| {
                    let u = i.max(first) as f32 / (TONE_STEPS - 1) as f32;
                    let m = (u * u * NORM_MAX).max(1e-9);
                    (params.tone(m) - lift) / m
                })
                .collect(),
        );
        SlideEngine {
            params,
            norm,
            gain,
            lift,
            gray,
            curves: None,
        }
    }

    /// The engine with per-channel output curves (`curves::gradation_luts`).
    pub fn with_curves(self, curves: Option<[Vec<u16>; 3]>) -> SlideEngine {
        SlideEngine {
            curves: curves.map(Arc::new),
            ..self
        }
    }

    pub fn params(&self) -> &SlideParams {
        &self.params
    }

    /// A block of pixels: 14-bit linear in, 14-bit gamma-2.0 out.
    fn block(&self, src: &[[u16; 3]], dst: &mut [[u16; 3]]) {
        let n = src.len();
        let mut p = [[0.0f32; BLOCK]; 3];
        for (c, p) in p.iter_mut().enumerate() {
            look_up(&self.norm[c], src, c, p);
        }
        let [r, g, b] = &mut p;
        let sat = self.params.saturation;
        if sat != 1.0 {
            for ((r, g), b) in r.iter_mut().zip(g.iter_mut()).zip(b.iter_mut()) {
                let y = 0.25 * *r + 0.5 * *g + 0.25 * *b;
                // Keep every channel at or above zero by limiting the push away from gray.
                let lowest = r.min(*g).min(*b);
                let k = if lowest < y {
                    sat.min(y / (y - lowest))
                } else {
                    sat
                };
                for v in [r, g, b] {
                    *v = y + k * (*v - y);
                }
            }
        }
        // The norm and the tone table's gain at it, linearly interpolated.
        let (mut m, mut x, mut t) = ([0.0f32; BLOCK], [0.0f32; BLOCK], [0.0f32; BLOCK]);
        let last = (TONE_STEPS - 1) as f32;
        for ((((m, x), r), g), b) in m.iter_mut().zip(&mut x).zip(&*r).zip(&*g).zip(&*b) {
            *m = r.max(*g).max(*b);
            *x = ((*m / NORM_MAX).max(0.0).sqrt() * last).min(last);
        }
        interpolate(&self.gain, &x, n, &mut t);
        for (t, m) in t.iter_mut().zip(&m) {
            *t *= m;
        }
        let lift = self.lift;
        let black = round14(lift.sqrt() * 16383.0);
        for (c, p) in p.iter().enumerate() {
            for (((d, v), m), t) in dst.iter_mut().zip(p).zip(&m).zip(&t) {
                let top = lift + t;
                let toward_white = ((top - PATH_TO_WHITE) / (1.0 - PATH_TO_WHITE)).clamp(0.0, 1.0);
                let w = toward_white * toward_white;
                let o = lift + v * (t / m);
                let o = o + w * (top - o);
                let o = round14(o.clamp(0.0, 1.0).sqrt() * 16383.0);
                d[c] = if *m <= 0.0 { black } else { o };
            }
        }
    }

    fn render_bands(&self, linear: &Image, rows: usize) -> Image {
        let mut out = Image::new(linear.width, linear.height);
        let line = linear.width * 3;
        let curves = self.curves.as_deref();
        par_bands(&mut out, rows, |y0, band| {
            let src = &linear.data[y0 * line..y0 * line + band.len()];
            let (src, dst) = (src.as_chunks::<3>().0, band.as_chunks_mut::<3>().0);
            for (s, d) in src.chunks(BLOCK).zip(dst.chunks_mut(BLOCK)) {
                self.block(s, d);
                if let Some(mix) = self.gray {
                    for d in d {
                        let g = mix.apply(d);
                        d.fill(curves.map_or(g, |t| t[0][usize::from(g)]));
                    }
                } else if let Some(t) = curves {
                    for d in d {
                        for c in 0..3 {
                            d[c] = t[c][usize::from(d[c])];
                        }
                    }
                }
            }
        });
        out
    }
}

impl Engine for SlideEngine {
    fn render(&self, linear: &Image) -> Image {
        self.render_bands(linear, band_rows(linear.width, linear.height))
    }

    fn grayscale(&self) -> bool {
        self.gray.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::negative::pixels;

    const PRINT: NegOutput = NegOutput::Print { contrast: 1.0 };

    /// The tone table's gain at norm `m`, linearly interpolated.
    fn gain_at(e: &SlideEngine, m: f32) -> f32 {
        let x =
            ((m / NORM_MAX).max(0.0).sqrt() * (TONE_STEPS - 1) as f32).min((TONE_STEPS - 1) as f32);
        let i = (x as usize).min(TONE_STEPS - 2);
        let f = x - i as f32;
        e.gain[i] + (e.gain[i + 1] - e.gain[i]) * f
    }

    /// One pixel worked out on its own: the oracle for the blocks.
    fn pixel(e: &SlideEngine, s: &[u16; 3]) -> [u16; 3] {
        let mut x: [f32; 3] = std::array::from_fn(|c| e.norm[c][usize::from(s[c].min(16383))]);
        let sat = e.params.saturation;
        if sat != 1.0 {
            let y = 0.25 * x[0] + 0.5 * x[1] + 0.25 * x[2];
            // Keep every channel at or above zero by limiting the push away from gray.
            let lowest = x.iter().copied().fold(f32::MAX, f32::min);
            let k = if lowest < y {
                sat.min(y / (y - lowest))
            } else {
                sat
            };
            x = x.map(|v| y + k * (v - y));
        }
        let m = x[0].max(x[1]).max(x[2]);
        if m <= 0.0 {
            return [(e.lift.sqrt() * 16383.0).round() as u16; 3];
        }
        let t = m * gain_at(e, m);
        let top = e.lift + t;
        let toward_white = ((top - PATH_TO_WHITE) / (1.0 - PATH_TO_WHITE)).clamp(0.0, 1.0);
        let w = toward_white * toward_white;
        x.map(|v| {
            let o = e.lift + v * (t / m);
            let o = o + w * (top - o);
            (o.clamp(0.0, 1.0).sqrt() * 16383.0).round() as u16
        })
    }

    #[test]
    fn blocks_match_each_pixel() {
        let mut img = crate::pipeline::tests::noisy(311, 9);
        img.data[..9].copy_from_slice(&[0, 0, 0, u16::MAX, 16383, 0, 5, 0, 0]);
        for output in [NegOutput::Flat, PRINT] {
            for saturation in [1.0, 0.0, 1.8] {
                for (black, blacks) in [([0.0; 3], 0.0), ([0.02, 0.4, 0.1], 0.0), ([0.0; 3], 0.8)] {
                    let p = SlideParams {
                        saturation,
                        tone: PrintTone {
                            blacks,
                            ..PrintTone::default()
                        },
                        black,
                        white: [0.5, 0.7, 0.9],
                        exposure: 0.8,
                        ..SlideParams::identity(output)
                    };
                    let e = SlideEngine::new(p, None);
                    let px = img.data.as_chunks::<3>().0.iter();
                    let want: Vec<[u16; 3]> = px.map(|s| pixel(&e, s)).collect();
                    assert!(
                        e.render(&img).data.as_chunks::<3>().0 == want,
                        "{:?}",
                        e.params
                    );
                }
            }
        }
    }

    fn image(px: &[[u16; 3]]) -> Image {
        let mut img = Image::new(px.len(), 1);
        for (i, p) in px.iter().enumerate() {
            img.data[i * 3..i * 3 + 3].copy_from_slice(p);
        }
        img
    }

    /// A slide-like scan: a neutral ramp over 7 stops, times a per-channel cast, plus a flare
    /// floor.
    fn ramp(cast: [f32; 3], flare: f32) -> Image {
        let px: Vec<[u16; 3]> = (0..2000)
            .map(|i| {
                let l = 0.9 * (-(i as f32) / 1999.0 * 7.0).exp2();
                std::array::from_fn(|c| ((flare + l * cast[c]) * 16383.0) as u16)
            })
            .collect();
        image(&px)
    }

    fn render(p: &SlideParams, img: &Image) -> Image {
        SlideEngine::new(p.clone(), None).render(img)
    }

    fn spread(px: &[u16]) -> i32 {
        i32::from(*px.iter().max().unwrap()) - i32::from(*px.iter().min().unwrap())
    }

    #[test]
    fn neutral_ramp_stays_neutral_and_monotonic() {
        let img = ramp([1.0; 3], 0.002);
        let p = SlideParams::analyze(&pixels(&img), PRINT, false, 0.0);
        let out = render(&p, &img);
        let mut last = u16::MAX;
        for px in out.data.as_chunks::<3>().0 {
            assert!(spread(px) <= 2, "{px:?}");
            assert!(px[1] <= last, "not monotonic at {px:?}");
            last = px[1];
        }
        // The brightest step sits near white, the darkest near black.
        assert!(out.data[1] > 15500, "{}", out.data[1]);
        assert!(out.data[out.data.len() - 2] < 3000);
    }

    #[test]
    fn auto_balance_removes_a_moderate_cast() {
        let img = ramp([1.0, 0.85, 0.7], 0.0);
        let p = SlideParams::analyze(&pixels(&img), PRINT, false, 0.0);
        let out = render(&p, &img);
        for px in out.data.as_chunks::<3>().0.iter().step_by(50) {
            assert!(spread(px) <= 40, "{px:?}");
        }
        // B&W films are left unbalanced.
        let g = SlideParams::analyze(&pixels(&img), PRINT, true, 0.0);
        assert_eq!(g.white[0], g.white[1]);
    }

    #[test]
    fn auto_balance_is_capped() {
        // Two stops of blue cast: only MAX_AUTO_BALANCE_STOPS of it is taken out.
        let img = ramp([0.25, 0.5, 1.0], 0.0);
        let p = SlideParams::analyze(&pixels(&img), PRINT, false, 0.0);
        let stops = (p.white[2] / p.white[1]).log2();
        assert!((stops - MAX_AUTO_BALANCE_STOPS).abs() < 0.01, "{stops}");
    }

    #[test]
    fn saturated_overexposed_colors_do_not_clip_or_change_hue() {
        let p = SlideParams::identity(PRINT);
        // A saturated orange at three exposures, the brightest well past white.
        let img = image(&[[4000, 2000, 500], [8000, 4000, 1000], [16000, 8000, 2000]]);
        let out = render(&p, &img);
        let px = out.data.as_chunks::<3>().0;
        for o in px {
            assert!(o.iter().all(|&v| v < 16383), "{o:?}");
        }
        // Below the path to white the ratios of the linear values are kept.
        let lin = |v: u16| (f32::from(v) / 16383.0).powi(2);
        let r = lin(px[0][1]) / lin(px[0][0]);
        assert!((r - 0.5).abs() < 0.01, "{r}");
    }

    #[test]
    fn flat_clips_at_most_its_share() {
        let img = ramp([1.0, 0.9, 0.8], 0.001);
        let p = SlideParams::analyze(&pixels(&img), NegOutput::Flat, false, 0.0);
        let out = render(&p, &img);
        let clipped = out.data.iter().filter(|&&v| v >= 16383).count();
        assert!(clipped as f64 <= out.data.len() as f64 * FLAT_CLIP_SHARE + 3.0);
        assert!(out.data.iter().max().unwrap() > &15000);
    }

    #[test]
    fn neutral_balance_neutralizes_the_patch() {
        let img = ramp([1.0, 0.9, 0.8], 0.0);
        let mut p = SlideParams::analyze(&pixels(&img), PRINT, false, 0.0);
        let patch = [6000.0, 4000.0, 5000.0];
        p.balance = p.neutral_balance(patch);
        let out = render(&p, &image(&[patch.map(|v| v as u16)]));
        assert!(spread(&out.data) <= 2, "{:?}", out.data);
    }

    #[test]
    fn saturation_moves_colors_but_not_neutrals() {
        let mut p = SlideParams::identity(PRINT);
        p.saturation = 1.5;
        let img = image(&[[5000, 5000, 5000], [6000, 4000, 3000]]);
        let out = render(&p, &img);
        let plain = render(&SlideParams::identity(PRINT), &img);
        assert_eq!(out.data[..3], plain.data[..3]);
        assert!(spread(&out.data[3..]) > spread(&plain.data[3..]));
    }

    /// A neutral ramp over 10 stops (Dmax 3) whose channels faded to `kept` of their density,
    /// plus a flare floor.
    fn faded(kept: [f32; 3]) -> Image {
        let px: Vec<[u16; 3]> = (0..2000)
            .map(|i| {
                let d = i as f32 / 1999.0 * 10.0 * std::f32::consts::LOG10_2;
                std::array::from_fn(|c| ((0.001 + 0.9 * 10f32.powf(-d * kept[c])) * 16383.0) as u16)
            })
            .collect();
        image(&px)
    }

    #[test]
    fn restoration_gives_a_faded_dye_its_density_back() {
        // Cyan dye kept 60 % of its density: the red channel's shadows are far too light.
        let img = faded([0.6, 1.0, 0.95]);
        let p = SlideParams::analyze(&pixels(&img), PRINT, false, 1.0);
        assert!(
            (p.fade.gamma[0] - 1.0 / 0.6).abs() < 0.15,
            "{:?}",
            p.fade.gamma
        );
        assert!(p.fade.gamma[1] < 1.05, "{:?}", p.fade.gamma);
        assert!(p.fade.strongest() > 1.5);
        let out = render(&p, &img);
        let plain = render(
            &SlideParams::analyze(&pixels(&img), PRINT, false, 0.0),
            &img,
        );
        // Restored, the ramp is near neutral from highlights to shadows; unrestored, the
        // shadows go red.
        let worst = |o: &Image| {
            o.data
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| spread(p))
                .max()
                .unwrap()
        };
        assert!(worst(&out) < 400, "{}", worst(&out));
        assert!(
            worst(&plain) > 5 * worst(&out),
            "{} {}",
            worst(&plain),
            worst(&out)
        );
    }

    #[test]
    fn an_unfaded_slide_needs_no_restoration() {
        let p = SlideParams::analyze(&pixels(&faded([1.0; 3])), PRINT, false, 1.0);
        assert!(p.fade.strongest() < 1.05, "{:?}", p.fade.gamma);
        // Off by default, and never for B&W.
        let q = SlideParams::analyze(&pixels(&faded([0.6, 1.0, 1.0])), PRINT, false, 0.0);
        assert_eq!(q.fade.restore, 0.0);
        let g = SlideParams::analyze(&pixels(&faded([0.6, 1.0, 1.0])), PRINT, true, 1.0);
        assert_eq!(g.fade, Fade::default());
    }

    #[test]
    fn params_round_trip_and_old_settings_default() {
        let p = SlideParams::analyze(&pixels(&ramp([1.0; 3], 0.0)), PRINT, false, 1.0);
        let v = plist::to_value(&p).unwrap();
        let back: SlideParams = plist::from_value(&v).unwrap();
        assert_eq!(back, p);
        let mut d = plist::Dictionary::new();
        d.insert("Black".into(), plist::to_value(&[0.0f32; 3]).unwrap());
        d.insert("White".into(), plist::to_value(&[1.0f32; 3]).unwrap());
        d.insert("Output".into(), plist::to_value(&NegOutput::Flat).unwrap());
        let min: SlideParams = plist::from_value(&plist::Value::Dictionary(d)).unwrap();
        assert_eq!(min, SlideParams::identity(NegOutput::Flat));
    }

    /// Blacks up lifts no light to a neutral gray, and the darkest samples rise from there.
    #[test]
    fn lifted_blacks_are_neutral_and_rise() {
        let p = SlideParams {
            tone: PrintTone {
                blacks: 1.0,
                ..PrintTone::default()
            },
            ..SlideParams::identity(PRINT)
        };
        let px: Vec<[u16; 3]> = (0..400).map(|v| [v, v / 2, v / 4]).collect();
        let out = SlideEngine::new(p, None).render(&image(&px));
        let out = out.data.as_chunks::<3>().0;
        assert!(out[0][0] > 2000 && out[0] == [out[0][0]; 3], "{:?}", out[0]);
        assert!(out.windows(2).all(|w| w[1][0] >= w[0][0]));
        assert!(out[399][0] > out[399][2]);
    }
}
