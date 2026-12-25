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
//!    neutral (a path to white), and only colors near neutral: a strong color keeps its color. Shadow recovery, when asked for, lifts the dense shadows that lie
//!    above the scan's noise and takes the color out of the noise ([`Recovery`]);
//! 6. encoding as the classic engine's output (gamma 2.0, scanner RGB), so the scanner's input
//!    profile describes it like a classic develop.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::color::GrayMix;
use crate::helpers::{BLOCK, interpolate, look_up, percentile, round14};
use crate::image::Image;
use crate::negative::{FlatFit, NegOutput, tail_bin};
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
    /// Dense-shadow recovery; Flat ignores it.
    #[serde(rename = "Recovery", default)]
    pub recovery: Recovery,
}

/// Dense-shadow recovery (docs/roadmap/modern-slide-engine.md, phase 3). Slide film holds detail
/// at densities that a print curve shows as black, down to where the scanner's noise takes over.
/// The recovery brightens what lies between that noise and the normal shadows, in stops, most
/// halfway between the two: noise stays as dark as it was, and nothing above the shadows moves.
/// How far it goes follows from the room between the ends, so a noisy scan gets less.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Recovery {
    /// How much of the recovery applies: 0 none, 1 all of it.
    #[serde(rename = "Amount", default)]
    pub amount: f32,
    /// The noise (standard deviation) per channel in the darkest parts of the picture, linear,
    /// 0..1 of full scale, at the size the fit looks at (1024 pixels): what shows when the whole
    /// picture is on the screen or in a print. Single pixels of a large scan have more. 0 in a
    /// setting from before the recovery, whose noise nobody measured.
    #[serde(rename = "Noise", default)]
    pub noise: [f32; 3],
    /// The darkest level per channel, linear, which the noise lies about: the film's densest area
    /// is a little above the fit's black.
    #[serde(rename = "Darkest", default)]
    pub darkest: [f32; 3],
}

impl Recovery {
    /// Measures the noise on linear pixels in reading order: how much neighbors differ in the
    /// darkest tenth. Only the smaller half of the differences counts, so edges and texture move
    /// it little.
    fn measure(px: &[[f32; 3]]) -> Recovery {
        let luma = |p: &[f32; 3]| (p[0] + 2.0 * p[1] + p[2]) / 4.0;
        let mut l: Vec<f32> = px.iter().map(luma).collect();
        let dark = percentile(&mut l, 0.1).unwrap_or(0.0);
        let pairs: Vec<&[[f32; 3]]> = px
            .windows(2)
            .filter(|w| luma(&w[0]) <= dark && luma(&w[1]) <= dark)
            .collect();
        let darkest = std::array::from_fn(|c| {
            let mut v: Vec<f32> = px.iter().map(|p| p[c]).collect();
            percentile(&mut v, 0.001).unwrap_or(0.0)
        });
        if pairs.len() < MIN_NOISE_PAIRS {
            return Recovery {
                amount: 0.0,
                noise: [TYPICAL_NOISE; 3],
                darkest,
            };
        }
        let noise = std::array::from_fn(|c| {
            let mut d: Vec<f32> = pairs.iter().map(|w| (w[0][c] - w[1][c]).abs()).collect();
            let half = d.len() / 2;
            d.select_nth_unstable_by(half, f32::total_cmp);
            let mean = d[..half].iter().sum::<f32>() / half as f32;
            (mean / LOWER_HALF_MEAN).max(LEAST_NOISE)
        });
        Recovery {
            amount: 0.0,
            noise,
            darkest,
        }
    }

    /// Whether a fit measured the noise.
    pub fn is_measured(&self) -> bool {
        self.noise != [0.0; 3]
    }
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
/// Which colors take the path to white, by their smallest channel over their largest, in linear
/// light: none up to the first, all of the way from the second. Whites on real slides are warm:
/// sunlit surf and white paint on Ektachrome E100 lie at 0.6 to 0.85, bright yellow tape at 0.25 to
/// 0.45 (#838).
const NEAR_NEUTRAL: (f32, f32) = (0.45, 0.65);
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
/// Width and number of the bins [`SlideParams::flat_unclipped`] counts normalized values in.
const FLAT_BIN: f32 = 1.0 / 4096.0;
const FLAT_BINS: usize = (NORM_MAX / FLAT_BIN) as usize;
/// The percentile each channel's shadow depth is read at for the fade fit: in the shadows, above
/// the noise at the very bottom.
const FADE_SHADOW: f32 = 0.02;
/// Share of the common black level the fade fit takes as flare.
const FADE_FLARE: f32 = 0.5;
/// Least shadow depth (density) the fade fit divides by.
const MIN_FADE_DEPTH: f32 = 0.2;
/// The noise taken for a picture too small to measure it on, or never measured: two 14-bit
/// levels.
const TYPICAL_NOISE: f32 = 2.0 / 16383.0;
/// Fewest neighboring dark pixels the noise is measured on.
const MIN_NOISE_PAIRS: usize = 64;
/// Mean of the smaller half of the differences between two samples with noise of 1 (normal).
const LOWER_HALF_MEAN: f32 = 0.459;
/// Least noise the recovery counts on: half a 14-bit level, the rounding of the samples.
const LEAST_NOISE: f32 = 0.5 / 16383.0;
/// Where the shadow recovery starts, in noise standard deviations.
const RECOVERY_SNR: f32 = 3.0;
/// Where it ends: normalized scene value, about a stop under mid gray, so that normal shadows keep
/// their contrast.
const RECOVERY_TOP: f32 = 0.1;
/// Most stops it lifts by, and the most per stop between its ends. The second keeps the curve
/// rising: its slope in stops stays above 1 - 3.1 times this.
const RECOVERY_STOPS: f32 = 2.0;
const RECOVERY_SHARE: f32 = 0.2;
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
        let recovery = Recovery::measure(&px);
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
            recovery,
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
            recovery: Recovery::default(),
        }
    }

    /// These parameters with the Flat output, for every sample of `linear` (a scan's linear
    /// data): the black goes down and the white up, in step so that neutrals stay neutral, until
    /// no more than [`FLAT_CLIP_SHARE`] of the pixels clip at each end. Pixels that the sensor
    /// clipped (clear film, open light) have no detail to keep and do not count. Saturation above
    /// the film's own is left out, because it takes the weakest channel of strong colors to 0.
    pub fn flat_unclipped(&self, linear: &Image) -> (SlideParams, FlatFit) {
        let mut p = SlideParams {
            output: NegOutput::Flat,
            saturation: self.saturation.min(1.0),
            ..self.clone()
        };
        let px = linear.data.as_chunks::<3>().0;
        let kept = || px.iter().filter(|p| p.iter().all(|&v| v < CLIPPED));
        let mut levels = [(); 3].map(|()| vec![0u64; usize::from(CLIPPED)]);
        for s in kept() {
            for c in 0..3 {
                levels[c][usize::from(s[c])] += 1;
            }
        }
        let total: u64 = levels[0].iter().sum();
        let allowed = (FLAT_CLIP_SHARE * total as f64) as u64;
        // How far a black moves per channel for the same step of a neutral: along the white
        // balance, or alike where the restoration works above one common black.
        let step = if p.fade.restore > 0.0 {
            [1.0; 3]
        } else {
            p.white
        };
        let down = (0..3)
            .filter_map(|c| {
                let v = tail_bin(levels[c].iter().enumerate(), allowed)?;
                // One level lower, so the darkest sample kept is above black. No light is black.
                let dark = ((v as f32 - 1.0) / 16383.0).max(0.0);
                Some((p.black[c] - dark) / step[c].max(1e-6))
            })
            .fold(0.0, f32::max);
        p.black = std::array::from_fn(|c| p.black[c] - down * step[c]);
        // Each pixel's largest channel, which the tone curve looks at.
        let hist = |p: &SlideParams| {
            let norm = p.norm_tables();
            let mut hist = vec![0u64; FLAT_BINS + 1];
            for s in kept() {
                let v = std::array::from_fn(|c| norm[c][usize::from(s[c])]);
                let m = saturate(v, p.saturation).into_iter().fold(0.0, f32::max);
                hist[((m / FLAT_BIN) as usize).min(FLAT_BINS)] += 1;
            }
            hist
        };
        let share = |n: u64| n as f64 / total.max(1) as f64;
        let over = |h: &[u64]| h[(1.0 / FLAT_BIN) as usize..].iter().sum::<u64>();
        let under = |p: &SlideParams| {
            (0..3)
                .map(|c| {
                    let end = (p.black[c] * 16383.0).ceil().max(0.0) as usize;
                    levels[c].iter().take(end).sum::<u64>()
                })
                .max()
                .unwrap_or(0)
        };
        let clipped_before = share(over(&hist(self)) + under(self));
        let mut widened = 1.0;
        let mut h = hist(&p);
        // Once, or again when values lie past the last bin.
        for _ in 0..3 {
            let last = tail_bin(h.iter().enumerate().rev(), allowed).unwrap_or(0);
            // The upper edge of the brightest bin that has to stay.
            let top = (last + 1) as f32 * FLAT_BIN;
            if top <= 1.0 {
                break;
            }
            let k = top * 1.001;
            widened *= k;
            p.white = p.white.map(|w| w * k);
            h = hist(&p);
            if last < FLAT_BINS {
                break;
            }
        }
        let edge = |i: Option<usize>| (i.unwrap_or(0) as f32 * FLAT_BIN).min(1.0).sqrt();
        let fit = FlatFit {
            widened,
            clipped_before,
            clipped: share(over(&h) + under(&p)),
            min: edge(h.iter().position(|&n| n > 0)),
            max: edge(h.iter().rposition(|&n| n > 0)),
        };
        (p, fit)
    }

    /// The black-subtracted, restored, normalized value of each 14-bit sample, per channel.
    fn norm_tables(&self) -> [Vec<f32>; 3] {
        let g = self.gains();
        std::array::from_fn(|c| {
            (0..16384u16)
                .map(|v| self.fade.apply(c, f32::from(v) / 16383.0 - self.black[c]) * g[c])
                .collect()
        })
    }

    /// The normalized value the shadow recovery starts at, [`RECOVERY_SNR`] times the noise above
    /// the darkest level, in the channel where that is the most. None when there is nothing to recover: Flat, an amount of 0, or noise up
    /// to the normal shadows.
    fn recovery_floor(&self) -> Option<f32> {
        if self.recovery.amount <= 0.0 || self.output == NegOutput::Flat {
            return None;
        }
        let g = self.gains();
        let floor = (0..3)
            .map(|c| {
                let noise = if self.recovery.is_measured() {
                    self.recovery.noise[c]
                } else {
                    TYPICAL_NOISE
                };
                let above = (self.recovery.darkest[c] - self.black[c]).max(0.0);
                self.fade.apply(c, above + RECOVERY_SNR * noise) * g[c]
            })
            .fold(1e-6, f32::max);
        (floor < RECOVERY_TOP).then_some(floor)
    }

    /// The norm after the shadow recovery from `floor` up.
    fn recover(&self, m: f32, floor: f32) -> f32 {
        if m <= floor || m >= RECOVERY_TOP {
            return m;
        }
        let room = (RECOVERY_TOP / floor).log2();
        let t = (m / floor).log2() / room;
        let stops = most_stops(floor) * self.recovery.amount.min(1.0);
        m * (stops * 16.0 * (t * (1.0 - t)).powi(2)).exp2()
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
                let m = self.recovery_floor().map_or(m, |f| self.recover(m, f));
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

/// The most the shadow recovery lifts by, in stops, when it starts at `floor`.
fn most_stops(floor: f32) -> f32 {
    (RECOVERY_SHARE * (RECOVERY_TOP / floor).log2()).min(RECOVERY_STOPS)
}

/// How near neutral a color is: its smallest channel over its largest, 1 for a gray. Of the scene
/// (`norm`, normalized values before the saturation, so that more saturation does not tint the
/// whites) or of the film (`norm` times `cast`, the white balance undone), the nearer one: clear
/// film and open light are neutral there, whatever the white balance makes of them.
#[inline(always)]
fn neutrality(norm: [f32; 3], cast: [f32; 3]) -> f32 {
    let ratio = |[r, g, b]: [f32; 3]| r.min(g).min(b) / r.max(g).max(b).max(1e-9);
    ratio(norm).max(ratio([
        norm[0] * cast[0],
        norm[1] * cast[1],
        norm[2] * cast[2],
    ]))
}

/// How far a pixel goes toward neutral on the path to white, 0 to 1: `top` is its largest channel
/// after the tone curve, `ratio` its [`neutrality`].
#[inline(always)]
fn whiten(top: f32, ratio: f32) -> f32 {
    let bright = ((top - PATH_TO_WHITE) / (1.0 - PATH_TO_WHITE)).clamp(0.0, 1.0);
    let (none, all) = NEAR_NEUTRAL;
    let neutral = ((ratio - none) / (all - none)).clamp(0.0, 1.0);
    bright * bright * neutral * neutral * (3.0 - 2.0 * neutral)
}

/// Saturation `sat` about a luminance estimate, in linear light. The push away from gray is
/// limited to keep every channel at or above zero.
#[inline(always)]
fn saturate([r, g, b]: [f32; 3], sat: f32) -> [f32; 3] {
    let y = 0.25 * r + 0.5 * g + 0.25 * b;
    let lowest = r.min(g).min(b);
    let k = if lowest < y {
        sat.min(y / (y - lowest))
    } else {
        sat
    };
    [r, g, b].map(|v| y + k * (v - y))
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
    /// Where the shadow recovery starts and how much color it takes out there.
    recover: Option<(f32, f32)>,
    /// Takes normalized values back to the film's own color, before white and balance.
    cast: [f32; 3],
    gray: Option<GrayMix>,
    curves: Option<Arc<[Vec<u16>; 3]>>,
}

impl SlideEngine {
    pub fn new(params: SlideParams, gray: Option<GrayMix>) -> SlideEngine {
        let norm = Arc::new(params.norm_tables());
        let recover = params
            .recovery_floor()
            // Less where there is little to lift, so that it does not stop short as noise grows.
            .map(|f| (f, params.recovery.amount.min(1.0) * most_stops(f).min(1.0)));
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
        let cast = params.gains().map(|g| 1.0 / g.max(1e-9));
        SlideEngine {
            params,
            cast,
            norm,
            gain,
            lift,
            recover,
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
        // B&W film has no color to keep: its base and the scanner's cast go to white like a gray.
        let mut near = [1.0f32; BLOCK];
        if self.gray.is_none() {
            for (((near, r), g), b) in near.iter_mut().zip(&*r).zip(&*g).zip(&*b) {
                *near = neutrality([*r, *g, *b], self.cast);
            }
        }
        let sat = self.params.saturation;
        if sat != 1.0 {
            for ((r, g), b) in r.iter_mut().zip(g.iter_mut()).zip(b.iter_mut()) {
                [*r, *g, *b] = saturate([*r, *g, *b], sat);
            }
        }
        if let Some((floor, amount)) = self.recover {
            // Near the noise the channels differ by chance, which the lift would show as colored
            // specks: the color goes as the signal sinks into the noise. None goes past the end
            // of the lift.
            for ((r, g), b) in r.iter_mut().zip(g.iter_mut()).zip(b.iter_mut()) {
                let m = r.max(*g).max(*b);
                let below_top = (1.0 - m / RECOVERY_TOP).max(0.0);
                let keep = 1.0 - amount * below_top / (1.0 + (m / floor) * (m / floor));
                let y = 0.25 * *r + 0.5 * *g + 0.25 * *b;
                [*r, *g, *b] = [*r, *g, *b].map(|v| y + keep * (v - y));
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
        let mut w = [0.0f32; BLOCK];
        for ((w, t), near) in w.iter_mut().zip(&t).zip(&near) {
            *w = whiten(lift + t, *near);
        }
        let black = round14(lift.sqrt() * 16383.0);
        for (c, p) in p.iter().enumerate() {
            for ((((d, v), m), t), w) in dst.iter_mut().zip(p).zip(&m).zip(&t).zip(&w) {
                let top = lift + t;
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
        let near = if e.gray.is_some() {
            1.0
        } else {
            neutrality(x, e.cast)
        };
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
        let w = whiten(top, near);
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
    fn bright_strong_colors_keep_their_color_and_near_neutrals_go_white() {
        let p = SlideParams {
            exposure: 2.0,
            ..SlideParams::identity(PRINT)
        };
        let lin = |v: u16| (f32::from(v) / 16383.0).powi(2);
        // Smallest over largest channel, in linear light, of a yellow two stops over white.
        let shown = |ratio: f32| {
            let img = image(&[[16000, 15200, (16000.0 * ratio) as u16]]);
            let o = render(&p, &img).data;
            assert!(lin(o[0]) > 0.99, "{o:?}");
            lin(o[2]) / lin(o[0])
        };
        for ratio in [0.1, 0.25, 0.44] {
            assert!((shown(ratio) - ratio).abs() < 0.01, "{}", shown(ratio));
        }
        // The whites of real slides are this warm, and must not turn cream.
        for ratio in [0.66, 0.8, 0.95] {
            assert!(shown(ratio) > 0.98, "{}", shown(ratio));
        }
        // The stronger the color, the more of it shows, with no step between the two.
        let steps: Vec<f32> = (0..=60).map(|i| shown(0.3 + 0.01 * i as f32)).collect();
        assert!(
            steps
                .windows(2)
                .all(|s| (0.0..0.06).contains(&(s[1] - s[0]))),
            "{steps:?}"
        );
    }

    #[test]
    fn clear_film_bw_film_and_saturated_warm_whites_still_go_white() {
        // Clear film under a strong white balance.
        let balanced = SlideParams {
            white: [0.3, 0.2, 0.12],
            ..SlideParams::identity(PRINT)
        };
        let clear = image(&[[16383; 3], [15000; 3]]);
        let out = render(&balanced, &clear);
        assert!(spread(&out.data) < 100, "{:?}", out.data);
        // B&W film on a base with a strong cast.
        let hot = SlideParams {
            exposure: 2.0,
            ..SlideParams::identity(PRINT)
        };
        let img = image(&[[16000, 12000, 6400]]);
        let mix = GrayMix::default();
        let out = SlideEngine::new(hot.clone(), Some(mix)).render(&img);
        assert!(out.data[0] > 16200, "{:?}", out.data);
        // More saturation does not bring color into a warm white.
        let warm = image(&[[16000, 13600, 11200]]);
        for saturation in [1.0, 1.5, 2.0] {
            let p = SlideParams {
                saturation,
                ..hot.clone()
            };
            let out = render(&p, &warm);
            assert!(spread(&out.data) < 100, "{saturation}: {:?}", out.data);
        }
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
    fn flat_unclipped_moves_both_ends_only_as_far_as_needed() {
        // Seven stops too bright and with a black above the darkest film, next to open light.
        let mut img = ramp([1.0, 0.9, 0.8], 0.0);
        let open = img.data.len();
        img.data.extend([16383; 300]);
        img.width += 100;
        let fit = SlideParams::analyze(&pixels(&img), PRINT, false, 0.0);
        let hot = SlideParams {
            exposure: 7.0,
            black: fit.white.map(|w| 0.05 * w),
            ..fit.clone()
        };
        let (p, f) = hot.flat_unclipped(&img);
        assert!(f.clipped_before > 0.1, "{f:?}");
        assert!(
            f.widened > 64.0 && f.clipped <= 2.0 * FLAT_CLIP_SHARE,
            "{f:?}"
        );
        assert_eq!((p.output, p.exposure), (NegOutput::Flat, 7.0));
        let out = render(&p, &img);
        let film = &out.data[..open];
        assert!(film.iter().all(|&v| v > 0 && v < 16383));
        assert!(
            film.iter().max().unwrap() > &15000,
            "not darker than needed"
        );
        // The fit's neutrals are still neutral.
        for px in film.as_chunks::<3>().0 {
            assert!(spread(px) <= 60, "{px:?}");
        }
        // Nothing clips now, so a second pass keeps it.
        assert_eq!(p.flat_unclipped(&img).0, p);
    }

    /// A slide in the dense shadows: neutral steps from 11 stops under white to 1, each a run of
    /// pixels with noise of `sigma` levels.
    fn dense(sigma: f32) -> (Image, Vec<std::ops::Range<usize>>) {
        let mut seed = 7u32;
        let mut noise = || {
            // Twelve uniform values make a near normal one.
            let sum: f32 = (0..12)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 16) as f32 / 65536.0
                })
                .sum();
            sum - 6.0
        };
        const RUN: usize = 3000;
        let mut px = Vec::new();
        for step in 0..21 {
            let l = 15000.0 * (0.5 * step as f32 - 11.0).exp2();
            for _ in 0..RUN {
                px.push([0; 3].map(|_: u16| (20.0 + l + sigma * noise()).round().max(0.0) as u16));
            }
        }
        let runs = (0..21).map(|i| i * RUN..(i + 1) * RUN).collect();
        (image(&px), runs)
    }

    fn recovered(p: &SlideParams, amount: f32) -> SlideParams {
        let mut p = p.clone();
        p.recovery.amount = amount;
        p
    }

    #[test]
    fn the_noise_is_measured_in_the_shadows() {
        for sigma in [1.0, 4.0, 12.0] {
            let (img, _) = dense(sigma);
            let p = SlideParams::analyze(&pixels(&img), PRINT, false, 0.0);
            for n in p.recovery.noise {
                let n = n * 16383.0;
                assert!((n / sigma - 1.0).abs() < 0.25, "{sigma}: {n}");
            }
        }
    }

    #[test]
    fn recovery_lifts_dense_shadows_and_leaves_noise_and_midtones() {
        let mean = |o: &Image, r: &std::ops::Range<usize>| {
            let v = &o.data[r.start * 3..r.end * 3];
            // Linear light: the output is gamma 2.
            v.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / v.len() as f64
        };
        let lifts = |sigma| {
            let (img, runs) = dense(sigma);
            let p = SlideParams::analyze(&pixels(&img), PRINT, false, 0.0);
            let (plain, up) = (render(&p, &img), render(&recovered(&p, 1.0), &img));
            let lift = |r| (mean(&up, r) / mean(&plain, r)).log2();
            runs.iter().map(lift).collect::<Vec<f64>>()
        };
        let clean = lifts(1.0);
        let most = clean.iter().copied().fold(0.0, f64::max);
        assert!((0.9..2.1).contains(&most), "{clean:?}");
        // From 2 stops under white up nothing moves.
        assert!(clean[18..].iter().all(|v| v.abs() < 0.01), "{clean:?}");
        // Noise leaves less room, and the shadows it hides stay as dark as they were.
        let noisy = lifts(40.0);
        let less = noisy.iter().copied().fold(0.0, f64::max);
        assert!(less < 0.75 * most, "{less} {most}");
        assert!(noisy[..4].iter().all(|v| *v < 0.15), "{noisy:?}");
    }

    #[test]
    fn recovery_takes_the_color_out_of_noise_and_keeps_it_in_the_picture() {
        let p = SlideParams::identity(PRINT);
        assert!(!p.recovery.is_measured());
        let floor = recovered(&p, 1.0).recovery_floor().unwrap() * 16383.0;
        let at = |k: f32| [k, 0.5 * k, 0.5 * k].map(|v| (v * floor).round() as u16);
        let img = image(&[at(1.0), at(100.0)]);
        let ratio = |o: &Image, i: usize| f32::from(o.data[3 * i]) / f32::from(o.data[3 * i + 1]);
        let (plain, up) = (render(&p, &img), render(&recovered(&p, 1.0), &img));
        assert!(ratio(&up, 0) - 1.0 < 0.7 * (ratio(&plain, 0) - 1.0));
        assert!((ratio(&up, 1) / ratio(&plain, 1) - 1.0).abs() < 0.01);
        // However noisy the scan, tones past the end of the lift keep all of their color.
        let mut noisy = recovered(&p, 1.0);
        noisy.recovery.noise = [0.03; 3];
        assert!(noisy.recovery_floor().is_some());
        let img = image(&[[2000, 1000, 500], [6000, 3000, 1000]]);
        assert_eq!(render(&noisy, &img), render(&p, &img));
    }

    #[test]
    fn the_recovery_curve_rises_and_flat_ignores_it() {
        for noise in [LEAST_NOISE, 1e-3, 1e-2, 0.04, 0.2] {
            for contrast in [0.4, 1.0, 2.5] {
                let mut p = recovered(&SlideParams::identity(NegOutput::Print { contrast }), 1.0);
                p.recovery.noise = [noise; 3];
                let y: Vec<f32> = (0..4000)
                    .map(|i| p.tone((i as f32 / 4000.0).powi(3)))
                    .collect();
                assert!(y.windows(2).all(|w| w[1] >= w[0]), "{noise} {contrast}");
            }
        }
        let img = ramp([1.0, 0.9, 0.8], 0.001);
        let flat = SlideParams::analyze(&pixels(&img), NegOutput::Flat, false, 0.0);
        assert_eq!(render(&flat, &img), render(&recovered(&flat, 1.0), &img));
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
