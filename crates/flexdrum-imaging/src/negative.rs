//! A density-domain negative conversion, the approach used by current tools (Negative Lab Pro,
//! NegPy, darktable's negadoctor): divide out the film base, take log density, normalize each
//! channel between its thinnest and densest image areas, then apply a print curve.
//!
//! This is an independent implementation of that general method, not a port of any of them.
//! `Flat` output keeps the normalized density as is: a low-contrast, unclipped positive meant as
//! the starting point for editing elsewhere.
//!
//! Optional extras on top of the per-channel conversion: a crosstalk correction (a 3x3 matrix on
//! the normalized densities that undoes some of the dyes' overlap, neutral-preserving), and a
//! roll fit (one set of film base and density ranges shared by every frame of a roll, see
//! [`Roll`]).

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::color::GrayMix;
use crate::density::{DensityScale, density_cutoff};
use crate::develop::Film;
use crate::gray_axis::GrayAxis;
use crate::helpers::{BLOCK, interpolate, look_up, percentile_rank_pct, round14};
use crate::image::Image;
use crate::pipeline::{Engine, band_rows, par_bands};
use crate::print_tone::PrintTone;
use crate::rebate;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum NegOutput {
    /// Normalized density with headroom at both ends; nothing clips.
    Flat,
    /// Photographic-paper-like S curve. `contrast` around 1.0 to 2.5.
    Print { contrast: f32 },
}

impl NegOutput {
    /// Percentage of image pixels a fit lets past each end of the density range (see
    /// [`NegativeParams::analyze`]), for one frame or a roll (`roll::fit`): 0.1 for Flat, 0.5
    /// for Print.
    pub(crate) fn fit_clip(self) -> f32 {
        match self {
            NegOutput::Flat => 0.1,
            NegOutput::Print { .. } => 0.5,
        }
    }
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
    /// Dye crosstalk correction strength: 0 is off, 1 the default model ([`crosstalk_matrix`]),
    /// up to [`MAX_CROSSTALK`].
    #[serde(rename = "Crosstalk", default)]
    pub crosstalk: f32,
    /// Color saturation, applied with the crosstalk correction on the normalized densities: 1
    /// keeps the film's colors, 0 is gray, up to [`MAX_SATURATION`]. Neutrals stay neutral.
    #[serde(rename = "Saturation", default = "one", skip_serializing_if = "is_one")]
    pub saturation: f32,
    /// The Print engine's tone sliders; Flat ignores them.
    #[serde(
        rename = "Tone",
        default,
        skip_serializing_if = "PrintTone::is_neutral"
    )]
    pub tone: PrintTone,
    /// The film base was sampled from the rebate (clear film between or around the frames),
    /// not estimated from the clearest pixels.
    #[serde(rename = "BaseFromRebate", default)]
    pub rebate_base: bool,
    /// The density ranges follow the film's grays ([`NegativeParams::level_grays`]). False for
    /// each channel's own thinnest and densest areas, as all fits were up to 0.1.2.
    #[serde(
        rename = "GrayLine",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub gray_line: bool,
    /// The roll this frame's fit is shared with, when it came from a roll fit.
    #[serde(rename = "Roll", default, skip_serializing_if = "Option::is_none")]
    pub roll: Option<Roll>,
    /// The match to a reference picture in the values above, for its strength slider.
    #[serde(
        rename = "ReferenceMatch",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub reference_match: Option<ReferenceMatch>,
}

/// What a match to a reference picture changed ([`NegativeParams::take_look`]), so that its
/// strength can change later: edits made after the match stay. A new fit of the density ranges
/// ends it, because the match is part of those.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReferenceMatch {
    /// How much of the match is in the values: 0 none, 1 all.
    #[serde(rename = "Amount")]
    pub amount: f32,
    /// What all of the match adds to the exposure, balance, crosstalk and Print contrast.
    #[serde(rename = "Exposure")]
    pub exposure: f32,
    #[serde(rename = "Balance")]
    pub balance: [f32; 3],
    #[serde(rename = "Crosstalk")]
    pub crosstalk: f32,
    #[serde(rename = "Contrast")]
    pub contrast: f32,
    /// What all of it multiplies each channel's density range by.
    #[serde(rename = "Ranges")]
    pub ranges: [f32; 3],
    /// What all of it adds to the tone sliders: a roll's frame takes those of the matched one.
    #[serde(
        rename = "Tone",
        default,
        skip_serializing_if = "PrintTone::is_neutral"
    )]
    pub tone: PrintTone,
}

/// A roll fit: film base and density ranges fitted over every frame of a strip or of several
/// scans, so the frames of one roll develop alike. A frame keeps the roll's values even when it
/// opts out (`follow` false, fitted on its own), so it can opt back in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Roll {
    /// Identifies the roll; frames with the same id share the fit.
    #[serde(rename = "Id")]
    pub id: String,
    /// How many frames the fit was made from.
    #[serde(rename = "Frames")]
    pub frames: u32,
    #[serde(rename = "Base")]
    pub base: [f32; 3],
    #[serde(rename = "DensityMin")]
    pub d_min: [f32; 3],
    #[serde(rename = "DensityMax")]
    pub d_max: [f32; 3],
    #[serde(rename = "RebateBase", default)]
    pub rebate_base: bool,
    /// As [`NegativeParams::gray_line`], for the roll's ranges.
    #[serde(
        rename = "GrayLine",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub gray_line: bool,
    /// This frame develops with the roll's fit; false when it was fitted on its own.
    #[serde(rename = "Follow")]
    pub follow: bool,
    /// The user made this roll fit (Fit roll, `flexctl negative`), rather than a fit that found
    /// several pictures on one image. Scans that share a preview's look keep an explicit roll
    /// and refit an automatic one (#319). Missing in older files: automatic.
    #[serde(
        rename = "Explicit",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub explicit: bool,
}

impl ReferenceMatch {
    /// What the match multiplies each density range by at its amount.
    fn range_scale(&self) -> [f32; 3] {
        self.ranges.map(|r| 1.0 + (r - 1.0) * self.amount)
    }
}

/// `a` plus `t` times `b`.
fn add_tone(a: PrintTone, b: PrintTone, t: f32) -> PrintTone {
    PrintTone {
        highlights: a.highlights + b.highlights * t,
        shadows: a.shadows + b.shadows * t,
        whites: a.whites + b.whites * t,
        blacks: a.blacks + b.blacks * t,
    }
}

fn one() -> f32 {
    1.0
}

fn is_one(v: &f32) -> bool {
    *v == 1.0
}

/// Strongest saturation the setting accepts.
pub const MAX_SATURATION: f32 = 2.0;

/// Weights of the gray that saturation moves colors toward or away from, per channel (as the
/// slide engine's): a rough luminance that leans on green.
const SATURATION_GRAY: [f32; 3] = [0.25, 0.5, 0.25];

/// The saturation matrix for `s` on normalized densities: each channel moved `s` times its
/// distance from the weighted gray. Rows sum to 1, so neutrals stay neutral.
pub fn saturation_matrix(s: f32) -> [[f32; 3]; 3] {
    std::array::from_fn(|r| {
        std::array::from_fn(|c| {
            let id = if r == c { 1.0 } else { 0.0 };
            (1.0 - s) * SATURATION_GRAY[c] + s * id
        })
    })
}

fn mul3(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum()))
}

/// Strongest crosstalk correction the setting accepts.
pub const MAX_CROSSTALK: f32 = 2.0;

/// Crosstalk strength new fits start with.
pub const DEFAULT_CROSSTALK: f32 = 0.7;

/// Density each unit of dye adds to each scanner channel, after the film's own masking: rows are
/// the red, green and blue channels, columns the cyan, magenta and yellow dyes. Typical of color
/// negative dyes as read through a scanner's filters; inferred from published dye curves, not
/// measured per film or on the 848.
const DYE_MIX: [[f32; 3]; 3] = [[1.00, 0.08, 0.02], [0.14, 1.00, 0.08], [0.05, 0.20, 1.00]];

/// The crosstalk correction for `strength`, applied to normalized densities (each channel's place
/// in its range). Its rows sum to 1, so equal places (a balanced neutral) stay equal: the
/// correction only moves colors. At strength 1 it is the inverse of [`DYE_MIX`], each row scaled
/// to sum to 1; other strengths scale its distance from the identity.
pub fn crosstalk_matrix(strength: f32) -> [[f32; 3]; 3] {
    let inv = invert3(DYE_MIX);
    std::array::from_fn(|r| {
        let sum: f32 = inv[r].iter().sum();
        std::array::from_fn(|c| {
            let id = if r == c { 1.0 } else { 0.0 };
            id + strength * (inv[r][c] / sum - id)
        })
    })
}

fn invert3(m: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let cof = |r: usize, c: usize| {
        let (r0, r1) = ((r + 1) % 3, (r + 2) % 3);
        let (c0, c1) = ((c + 1) % 3, (c + 2) % 3);
        m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0]
    };
    let det: f32 = (0..3).map(|c| m[0][c] * cof(0, c)).sum();
    // Transposed cofactors over the determinant.
    std::array::from_fn(|r| std::array::from_fn(|c| cof(c, r) / det))
}

const LOG2_10: f32 = std::f32::consts::LOG2_10;

/// Film gamma (density per log10 exposure) assumed when a density range is turned back into scene
/// stops for linear output: typical of color negative film. Inferred, not measured per film.
pub const FILM_GAMMA: f32 = 0.6;

fn density(v: u16, base: f32) -> f32 {
    DensityScale::full_scale().net_density(f32::from(v), base)
}

/// Net density up to which film counts as clear (the rebate, not picture).
const CLEAR_FILM: f32 = 0.06;

/// Narrowest green density range that Print stretches from black to white
/// ([`NegativeParams::limit_stretch`]).
const MIN_PRINT_RANGE: f32 = 0.9;

/// About how many pixels [`NegativeParams::level_grays`] reads, over all regions.
const GRAY_SAMPLES: usize = 4000;

/// About [`GRAY_SAMPLES`] pixels, as many from each region (all of a smaller one). Picked at
/// scattered places, the same ones every time: even steps through the rows of a picture can land
/// on a few columns only.
fn scattered(regions: &[Vec<[u16; 3]>]) -> Vec<[u16; 3]> {
    let share = GRAY_SAMPLES / regions.len().max(1);
    let mut out = Vec::with_capacity(GRAY_SAMPLES);
    for r in regions {
        if r.len() <= share {
            out.extend_from_slice(r);
            continue;
        }
        // Knuth's 64-bit linear congruential generator; its high bits are the scattered ones.
        let mut state = 0u64;
        out.extend((0..share).map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            r[(state >> 32) as usize % r.len()]
        }));
    }
    out
}

/// The pixels of a linear image.
pub fn pixels(image: &Image) -> Vec<[u16; 3]> {
    image.data.as_chunks::<3>().0.to_vec()
}

/// Count linear levels once per channel. If too few samples pass the film
/// or image filter, the fit uses the whole pool instead.
fn histograms(
    pixels: &[[u16; 3]],
    keep: impl Fn([u16; 3]) -> bool,
    minimum: usize,
) -> ([Vec<u64>; 3], usize) {
    // Include the full u16 range so even out-of-scale inputs retain their ranks.
    let mut hist = std::array::from_fn(|_| vec![0u64; usize::from(u16::MAX) + 1]);
    let mut count = 0;
    for accepted in [true, false] {
        for &p in pixels {
            if keep(p) == accepted {
                for c in 0..3 {
                    hist[c][p[c] as usize] += 1;
                }
                count += 1;
            }
        }
        if count >= minimum {
            break;
        }
    }
    (hist, count)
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
        NegativeParams::analyze_regions(&[pixels(preview)], base, output, clip)
    }

    /// [`NegativeParams::analyze`] over several regions at once (the frames of a strip, or
    /// several scans of a roll), each weighing about the same however large it is, so one set of
    /// ranges fits them all. Regions hold linear RGB pixels.
    pub fn analyze_regions(
        regions: &[Vec<[u16; 3]>],
        base: Option<[f32; 3]>,
        output: NegOutput,
        clip: f32,
    ) -> NegativeParams {
        let smallest = regions.iter().map(Vec::len).filter(|&n| n > 0).min();
        let per = smallest.unwrap_or(0).clamp(20_000, 400_000);
        let pool: Vec<[u16; 3]> = regions
            .iter()
            .flat_map(|r| {
                let step = r.len().div_ceil(per).max(1);
                r.iter().step_by(step).copied()
            })
            .collect();
        let base = base.unwrap_or_else(|| NegativeParams::estimate_base(&pool));
        // Range fit on image pixels only: the rebate and other clear film (density near 0 in every
        // channel) would pin all three black points to the base and leave the shadows unbalanced.
        let cutoff = base.map(|b| density_cutoff(|v| density(v, b) > CLEAR_FILM));
        let (hist, count) = histograms(
            &pool,
            |p| (0..3).any(|c| u32::from(p[c]) < cutoff[c]),
            pool.len() / 10 + 1,
        );
        let clip = clip.max(0.05);
        let mut d_min = [0.0; 3];
        let mut d_max = [0.0; 3];
        for c in 0..3 {
            // Density falls as the sample rises. Reverse the ranks, keeping
            // the original percentage rounding even at exact half steps.
            let at = |pct| {
                if count == 0 {
                    return 0.0;
                }
                let rank = count - 1 - percentile_rank_pct(count, pct);
                let v = tail_bin(hist[c].iter().enumerate(), rank as u64).unwrap();
                density(v as u16, base[c])
            };
            d_min[c] = at(clip);
            d_max[c] = at(100.0 - clip).max(d_min[c] + 0.05);
        }
        NegativeParams {
            base,
            d_min,
            d_max,
            output,
            exposure: 0.0,
            balance: [0.0; 3],
            crosstalk: 0.0,
            saturation: 1.0,
            tone: PrintTone::default(),
            rebate_base: false,
            gray_line: false,
            roll: None,
            reference_match: None,
        }
    }

    /// Widens a Flat fit's ranges to take in the clear film, so that the rebate stays above black.
    /// Print keeps it black. Only for a base sampled from the rebate: an estimate can be the light
    /// at a sprocket hole. Call it before [`Self::level_grays`], which keeps it in.
    pub(crate) fn keep_rebate(&mut self) {
        if self.output == NegOutput::Flat {
            self.d_min = self.d_min.map(|d| d.min(0.0));
        }
    }

    /// Moves the density ranges of a color negative's fit onto the film's grays ([`GrayAxis`]),
    /// found in the `regions` it was fitted to. Print keeps its green range, and so its
    /// brightness. Flat keeps the whole picture, so its ranges only grow: each takes in the one it
    /// had. Without enough picture to tell, the ranges stay as they are.
    pub fn level_grays(&mut self, regions: &[Vec<[u16; 3]>]) {
        // The holder and other opaque areas are not picture: too dense in every channel.
        let opaque = density_cutoff(|v| density(v, 1.0) > rebate::MAX_D);
        let densities: Vec<[f32; 3]> = scattered(regions)
            .into_iter()
            .filter(|p| p.iter().any(|&v| u32::from(v) >= opaque))
            .map(|p| std::array::from_fn(|c| density(p[c], self.base[c])))
            .filter(|d: &[f32; 3]| d.iter().any(|&v| v > CLEAR_FILM))
            .collect();
        let Some(grays) = GrayAxis::fit(&densities) else {
            return;
        };
        let [min, max] = match self.output {
            NegOutput::Flat => grays.green_covering(self.d_min, self.d_max),
            NegOutput::Print { .. } => [self.d_min[1], self.d_max[1]],
        };
        self.d_min = grays.at(min);
        self.d_max = grays.at(max);
        self.gray_line = true;
    }

    /// Keeps a flat color negative a little flat on Print, as paper does: stretched all the way
    /// from black to white, its contrast and colors get too strong. A green range under
    /// [`MIN_PRINT_RANGE`] is widened to it about its middle, and red and blue by the same
    /// factor, so grays stay gray. Flat does not stretch as far and keeps its ranges.
    pub(crate) fn limit_stretch(&mut self) {
        let k = MIN_PRINT_RANGE / (self.d_max[1] - self.d_min[1]);
        if k > 1.0 && matches!(self.output, NegOutput::Print { .. }) {
            self.widen(k);
        }
    }

    /// The same fit over another film base: every pixel keeps its place in the ranges.
    pub(crate) fn rebase(&mut self, base: [f32; 3]) {
        for c in 0..3 {
            let shift = (base[c] / self.base[c]).log10();
            self.d_min[c] += shift;
            self.d_max[c] += shift;
        }
        self.base = base;
    }

    /// Makes each density range `k` times as wide about its middle.
    fn widen(&mut self, k: f32) {
        for c in 0..3 {
            let mid = (self.d_min[c] + self.d_max[c]) / 2.0;
            let half = (self.d_max[c] - self.d_min[c]) / 2.0 * k;
            self.d_min[c] = mid - half;
            self.d_max[c] = mid + half;
        }
    }

    /// Takes other density ranges. When one of the two fits follows the gray line and the other
    /// does not, a balance set over the old ranges also holds the cast that only they had, so it
    /// is converted: what came out gray at the middle of the fit on the gray line still does. Not
    /// at the middle of the other one: that can be far from any picture, as old fits took in the
    /// holder. No balance stays none, and between fits of one kind it stays as it is. A match to a
    /// reference is part of the ranges it was made on, so it ends here: its strength cannot change
    /// any more.
    pub(crate) fn take_ranges(&mut self, d_min: [f32; 3], d_max: [f32; 3], gray_line: bool) {
        if self.gray_line != gray_line && self.balance.iter().any(|&b| b != 0.0) {
            let (old, new) = ((self.d_min, self.d_max), (d_min, d_max));
            let level = if gray_line { new } else { old };
            let green = (level.0[1] + level.1[1]) / 2.0;
            // The density of each channel at green's place in its range.
            let gray = |(min, max): ([f32; 3], [f32; 3]), c: usize| {
                min[c] + (green - min[1]) / (max[1] - min[1]) * (max[c] - min[c])
            };
            for c in [0, 2] {
                self.balance[c] += gray(old, c) - gray(new, c);
            }
        }
        self.d_min = d_min;
        self.d_max = d_max;
        self.gray_line = gray_line;
        self.reference_match = None;
    }

    /// Film base estimated from pixels: the clearest part of the negative, per channel. The
    /// 99.9th percentile ignores dust holes; clipped and open light around the film are left out
    /// (as for the rebate) unless there is next to nothing else.
    pub fn estimate_base(pixels: &[[u16; 3]]) -> [f32; 3] {
        let (hist, count) = histograms(pixels, rebate::film_filter(), pixels.len().div_ceil(100));
        let rank = (count.saturating_sub(1) as f32 * 0.999) as u64;
        hist.map(|bins| {
            let v = tail_bin(bins.iter().enumerate(), rank).unwrap_or(16383);
            (v as f32 / 16383.0).max(1e-4)
        })
    }

    /// Whether this frame is on a roll the user fitted ([`Roll::explicit`]).
    pub fn on_explicit_roll(&self) -> bool {
        self.roll.as_ref().is_some_and(|r| r.explicit)
    }

    /// Makes this frame part of a roll: takes the roll's base and ranges (when `follow`) and
    /// remembers them, `explicit` when the user fitted it ([`Roll::explicit`]). Adjustments
    /// (exposure, balance, contrast, crosstalk) stay the frame's own.
    pub fn join_roll(&mut self, id: &str, frames: u32, fit: &NegativeParams, explicit: bool) {
        self.base = fit.base;
        self.take_ranges(fit.d_min, fit.d_max, fit.gray_line);
        self.rebate_base = fit.rebate_base;
        self.roll = Some(Roll {
            id: id.to_string(),
            frames,
            base: fit.base,
            d_min: fit.d_min,
            d_max: fit.d_max,
            rebate_base: fit.rebate_base,
            gray_line: fit.gray_line,
            follow: true,
            explicit,
        });
    }

    /// Switches a roll frame between the roll's fit (`follow`) and `own`, a fit of this frame
    /// alone (its base stays the roll's: a single frame rarely shows its rebate). No-op for a
    /// frame that is not on a roll.
    pub fn follow_roll(&mut self, follow: bool, own: &NegativeParams) {
        let Some(roll) = self.roll.as_mut() else {
            return;
        };
        roll.follow = follow;
        self.base = roll.base;
        self.rebate_base = roll.rebate_base;
        let (d_min, d_max, gray_line) = if follow {
            (roll.d_min, roll.d_max, roll.gray_line)
        } else {
            (own.d_min, own.d_max, own.gray_line)
        };
        self.take_ranges(d_min, d_max, gray_line);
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

    /// The balance as a gain per channel on the scene-linear positive ([`Self::linear_positive`]),
    /// in stops: what white balance as temperature and tint works in.
    pub fn balance_log_gains(&self) -> [f32; 3] {
        let stops = self.scene_stops();
        std::array::from_fn(|c| -self.balance[c] * stops / (self.d_max[c] - self.d_min[c]))
    }

    /// The balance that gives the gains of [`Self::balance_log_gains`].
    pub fn balance_for_log_gains(&self, gains: [f32; 3]) -> [f32; 3] {
        let stops = self.scene_stops();
        std::array::from_fn(|c| -gains[c] * (self.d_max[c] - self.d_min[c]) / stops)
    }

    /// The matrix on normalized densities: the crosstalk correction, then saturation. None when
    /// both are off, so the plain per-channel lookup can render.
    pub fn color_matrix(&self) -> Option<[[f32; 3]; 3]> {
        let crosstalk = (self.crosstalk.abs() >= 1e-3)
            .then(|| crosstalk_matrix(self.crosstalk.clamp(0.0, MAX_CROSSTALK)));
        let saturation = ((self.saturation - 1.0).abs() >= 1e-3)
            .then(|| saturation_matrix(self.saturation.clamp(0.0, MAX_SATURATION)));
        match (crosstalk, saturation) {
            (Some(x), Some(s)) => Some(mul3(s, x)),
            (x, s) => x.or(s),
        }
    }

    /// Positive value 0..1 for a linear sample of channel c, without crosstalk correction.
    fn positive(&self, v: u16, c: usize) -> f32 {
        self.curve(self.place(v, c))
    }

    /// One linear pixel (14-bit scale, may be fractional) as [`Modern`] renders it, 0..1 per
    /// channel, computed directly instead of through tables: what a fit evaluates many times
    /// over with changing parameters.
    pub fn develop_pixel(&self, px: [f32; 3], gray: Option<GrayMix>) -> [f32; 3] {
        let n: [f32; 3] = std::array::from_fn(|c| {
            let d = DensityScale::full_scale().net_density(px[c].clamp(0.0, 16383.0), self.base[c])
                + self.exposure / LOG2_10
                - self.balance[c];
            (d - self.d_min[c]) / (self.d_max[c] - self.d_min[c])
        });
        let out: [f32; 3] = match self.color_matrix() {
            None => n.map(|v| self.curve(v)),
            Some(m) => std::array::from_fn(|c| {
                let v = m[c][0] * n[0] + m[c][1] * n[1] + m[c][2] * n[2];
                self.curve(v.clamp(CURVE_LO, CURVE_HI))
            }),
        };
        match gray {
            Some(mix) => {
                let q = out.map(|v| (v * 16383.0).round() as u16);
                [f32::from(mix.apply(&q)) / 16383.0; 3]
            }
            None => out,
        }
    }

    /// Takes the look of `matched` (a fit of `before`, this frame or one of its roll, to a
    /// reference): its exposure, balance, contrast, crosstalk and tone, and each channel's density
    /// range scaled as the fit scaled `before`'s. `amount` 0..1 goes part of the way from this
    /// frame's own values, and [`Self::set_match_amount`] changes it later. A frame that follows a
    /// roll stores the new ranges as the roll's too.
    pub fn take_look(&mut self, before: &NegativeParams, matched: &NegativeParams, amount: f32) {
        // An earlier match is taken out first, so that 0 is the frame without any.
        let earlier = self.reference_match.map_or([1.0; 3], |m| m.range_scale());
        self.set_match_amount(0.0);
        let (contrast, tone) = match (before.output, matched.output, self.output) {
            (
                NegOutput::Print { .. },
                NegOutput::Print { contrast: to },
                NegOutput::Print { contrast: own },
            ) => {
                // The match was fitted around these tone sliders, so a roll's other frames need
                // them.
                (to - own, add_tone(matched.tone, self.tone, -1.0))
            }
            _ => (0.0, PrintTone::default()),
        };
        self.reference_match = Some(ReferenceMatch {
            amount: 0.0,
            exposure: matched.exposure - self.exposure,
            balance: std::array::from_fn(|c| matched.balance[c] - self.balance[c]),
            crosstalk: matched.crosstalk - self.crosstalk,
            contrast,
            ranges: std::array::from_fn(|c| {
                earlier[c] * (matched.d_max[c] - matched.d_min[c])
                    / (before.d_max[c] - before.d_min[c])
            }),
            tone,
        });
        self.set_match_amount(amount);
    }

    /// Changes how much of the last match to a reference applies, 0..1. Changes made after the
    /// match stay on top of it. False when there is no match, or it is at `amount` already.
    /// A value can go past its slider's end (the render limits it), so that it comes back as it
    /// was.
    pub fn set_match_amount(&mut self, amount: f32) -> bool {
        let t = amount.clamp(0.0, 1.0);
        let Some(m) = self.reference_match.as_mut() else {
            return false;
        };
        if m.amount == t {
            return false;
        }
        let was = m.range_scale();
        let old = std::mem::replace(&mut m.amount, t);
        let (m, scale) = (*m, m.range_scale());
        let step = t - old;
        self.exposure += m.exposure * step;
        for c in 0..3 {
            self.balance[c] += m.balance[c] * step;
            let range = (self.d_max[c] - self.d_min[c]) * scale[c] / was[c];
            self.d_max[c] = self.d_min[c] + range;
        }
        self.crosstalk += m.crosstalk * step;
        self.tone = add_tone(self.tone, m.tone, step);
        if let NegOutput::Print { contrast } = &mut self.output {
            *contrast += m.contrast * step;
        }
        if let Some(roll) = self.roll.as_mut().filter(|r| r.follow) {
            roll.d_min = self.d_min;
            roll.d_max = self.d_max;
        }
        true
    }

    /// The output curve: positive value 0..1 for a place in the density range. The same for
    /// every channel.
    fn curve(&self, n: f32) -> f32 {
        match self.output {
            NegOutput::Flat => 0.04 + 0.92 * n.clamp(-0.04 / 0.92, 1.0 + 0.04 / 0.92),
            NegOutput::Print { contrast } => {
                let k = contrast.max(0.1) * 2.5;
                let s = |x: f32| (k * (x - 0.5)).tanh();
                (0.5 + 0.5 * s(self.tone.apply(n)) / s(1.0)).clamp(0.0, 1.0)
            }
        }
    }
}

/// How far past its density range the Flat engine's curve reaches before it clips, in places,
/// at each end.
pub const FLAT_HEADROOM: f32 = 0.04 / 0.92;

/// Share of samples a flat positive may clip at 0 or full scale (0.01 %).
pub const FLAT_CLIP_SHARE: f64 = 1e-4;

/// What [`NegativeParams::flat_unclipped`] or [`crate::slide::SlideParams::flat_unclipped`] did.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatFit {
    /// How much wider the ranges are; 1 when they were kept.
    pub widened: f32,
    /// Share of the film's samples that would clip with the ranges as they were.
    pub clipped_before: f64,
    /// Share of the film's samples that clip now.
    pub clipped: f64,
    /// The darkest and brightest output samples, 0..1.
    pub min: f32,
    pub max: f32,
}

/// Histogram bins of [`NegativeParams::flat_unclipped`] per place, over places -2 to 3.
const FLAT_BINS_PER_PLACE: f32 = 4096.0;
const FLAT_LO: f32 = -2.0;
const FLAT_HI: f32 = 3.0;

impl NegativeParams {
    /// These parameters with the Flat engine's output, for the film on `linear` (a scan's linear
    /// data): the density ranges are widened about their middles, the same for each channel so
    /// neutrals stay neutral, until no more than [`FLAT_CLIP_SHARE`] of the film's samples would
    /// clip at either end. On a color negative the holder and open light do not count
    /// ([`rebate::FilmMask`]): room for them would leave the picture a small part of the output
    /// range. On black-and-white `film` a dense sky looks the same as the holder, so all counts.
    pub fn flat_unclipped(&self, linear: &Image, film: Film) -> (NegativeParams, FlatFit) {
        let mut p = NegativeParams {
            output: NegOutput::Flat,
            ..self.clone()
        };
        let place: [Vec<f32>; 3] =
            std::array::from_fn(|c| (0..16384u16).map(|v| p.place(v, c)).collect());
        let m = p.color_matrix();
        let bins = ((FLAT_HI - FLAT_LO) * FLAT_BINS_PER_PLACE) as usize + 1;
        let bin = |v: f32| {
            (((v - FLAT_LO) * FLAT_BINS_PER_PLACE).round().max(0.0) as usize).min(bins - 1)
        };
        let mut hist = vec![0u64; bins];
        let mask = (film == Film::ColorNegative).then(|| rebate::FilmMask::find(linear));
        let width = linear.width.max(1);
        for (i, px) in linear.data.as_chunks::<3>().0.iter().enumerate() {
            if mask
                .as_ref()
                .is_some_and(|m| !m.is_film(i % width, i / width))
            {
                continue;
            }
            let n: [f32; 3] = std::array::from_fn(|c| place[c][usize::from(px[c].min(16383))]);
            let v = match &m {
                Some(m) => {
                    std::array::from_fn(|c| m[c][0] * n[0] + m[c][1] * n[1] + m[c][2] * n[2])
                }
                None => n,
            };
            for v in v {
                hist[bin(v)] += 1;
            }
        }
        let total: u64 = hist.iter().sum();
        let value = |i: usize| FLAT_LO + i as f32 / FLAT_BINS_PER_PLACE;
        // Share of samples outside the curve's reach once places are scaled by 1/k about 0.5.
        let clipped = |k: f32| {
            let out: u64 = hist
                .iter()
                .enumerate()
                .filter(|(i, _)| {
                    let v = 0.5 + (value(*i) - 0.5) / k;
                    !(-FLAT_HEADROOM..=1.0 + FLAT_HEADROOM).contains(&v)
                })
                .map(|(_, n)| n)
                .sum();
            out as f64 / total.max(1) as f64
        };
        // The places that leave half the allowed share outside at each end.
        let allowed = (FLAT_CLIP_SHARE / 2.0 * total as f64) as u64;
        let lo = tail_bin(hist.iter().enumerate(), allowed).map_or(0.5, value);
        let hi = tail_bin(hist.iter().enumerate().rev(), allowed).map_or(0.5, value);
        let reach = 0.5 + FLAT_HEADROOM;
        let k = ((0.5 - lo) / reach).max((hi - 0.5) / reach).max(1.0);
        let k = if k > 1.0 { k * 1.001 } else { 1.0 };
        let clipped_before = clipped(1.0);
        if k > 1.0 {
            p.widen(k);
        }
        let first = hist.iter().position(|&n| n > 0).unwrap_or(0);
        let last = hist.iter().rposition(|&n| n > 0).unwrap_or(0);
        let out = |i: usize| p.curve(0.5 + (value(i) - 0.5) / k);
        let fit = FlatFit {
            widened: k,
            clipped_before,
            clipped: clipped(k),
            min: out(first),
            max: out(last),
        };
        (p, fit)
    }
}

/// The first bin, walking `bins` in order, past which more than `allowed` samples were seen.
pub(crate) fn tail_bin<'a>(
    bins: impl Iterator<Item = (usize, &'a u64)>,
    allowed: u64,
) -> Option<usize> {
    let mut seen = 0;
    for (i, n) in bins {
        seen += n;
        if seen > allowed {
            return Some(i);
        }
    }
    None
}

pub struct Modern {
    params: NegativeParams,
    path: Arc<Path>,
    /// Gray output, and how it is mixed from the three channels.
    gray: Option<GrayMix>,
    /// The setting's levels and gradation curves, applied to the output (after the gray mix for gray).
    curves: Option<Arc<[Vec<u16>; 3]>>,
}

/// How [`Modern`] renders: a lookup per channel, or, with crosstalk correction or saturation,
/// places per channel, the matrix ([`NegativeParams::color_matrix`]), then the output curve.
enum Path {
    Lut([Vec<u16>; 3]),
    Matrix {
        place: [Vec<f32>; 3],
        m: [[f32; 3]; 3],
        curve: Vec<f32>,
    },
}

/// Places the matrix path's curve table covers, and its steps per unit.
const CURVE_LO: f32 = -1.0;
const CURVE_HI: f32 = 2.0;
const CURVE_STEPS: f32 = 2048.0;

impl Path {
    fn build(params: &NegativeParams) -> Path {
        let Some(m) = params.color_matrix() else {
            return Path::Lut(std::array::from_fn(|c| {
                (0..16384u16)
                    .map(|v| {
                        (params.positive(v, c) * 16383.0)
                            .round()
                            .clamp(0.0, 16383.0) as u16
                    })
                    .collect()
            }));
        };
        let n = ((CURVE_HI - CURVE_LO) * CURVE_STEPS) as usize + 1;
        Path::Matrix {
            place: std::array::from_fn(|c| (0..16384u16).map(|v| params.place(v, c)).collect()),
            m,
            curve: (0..n)
                .map(|i| params.curve(CURVE_LO + i as f32 / CURVE_STEPS) * 16383.0)
                .collect(),
        }
    }

    /// The tables for `params`, from a small cache of recent ones: every view render, export
    /// and thumbnail of a frame uses the same few.
    fn cached(params: &NegativeParams) -> Arc<Path> {
        static CACHE: PathCache = PathCache::new();
        CACHE.get(params)
    }
}

/// A small cache of recent [`Path`] tables, newest last.
struct PathCache(Mutex<Vec<(PathKey, Arc<Path>)>>);

impl PathCache {
    const fn new() -> PathCache {
        PathCache(Mutex::new(Vec::new()))
    }

    fn get(&self, params: &NegativeParams) -> Arc<Path> {
        let key = PathKey::of(params);
        if let Some(p) = self.0.lock().unwrap().iter().find(|(k, _)| *k == key) {
            return p.1.clone();
        }
        let path = Arc::new(Path::build(params));
        let mut cache = self.0.lock().unwrap();
        if cache.len() >= CACHED_PATHS {
            cache.remove(0);
        }
        cache.push((key, path.clone()));
        path
    }
}

/// Tables kept by a [`PathCache`] (each 100 to 220 KB).
const CACHED_PATHS: usize = 16;

/// Every parameter the tables depend on, as exact bits.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PathKey([u32; 21]);

impl PathKey {
    fn of(p: &NegativeParams) -> PathKey {
        let (print, contrast) = match p.output {
            NegOutput::Flat => (0, 0.0),
            NegOutput::Print { contrast } => (1, contrast),
        };
        let mut k = [print; 21];
        let values = [p.base, p.d_min, p.d_max, p.balance];
        let values = values.iter().flatten();
        let values = values.chain([&p.exposure, &contrast, &p.crosstalk, &p.saturation]);
        let t = &p.tone;
        let values = values.chain([&t.highlights, &t.shadows, &t.whites, &t.blacks]);
        for (k, v) in k.iter_mut().zip(values) {
            *k = v.to_bits();
        }
        PathKey(k)
    }
}

impl Modern {
    pub fn new(params: NegativeParams, gray: Option<GrayMix>) -> Modern {
        let path = Path::cached(&params);
        Modern {
            params,
            path,
            gray,
            curves: None,
        }
    }

    /// The engine with per-channel output curves (`curves::output_luts`).
    pub fn with_curves(self, curves: Option<[Vec<u16>; 3]>) -> Modern {
        Modern {
            curves: curves.map(Arc::new),
            ..self
        }
    }

    pub fn params(&self) -> &NegativeParams {
        &self.params
    }
}

/// A block of pixels through [`Path::Matrix`]: places, the matrix, then the curve table at each
/// result, linearly interpolated.
fn matrix_block(
    place: &[Vec<f32>; 3],
    m: &[[f32; 3]; 3],
    curve: &[f32],
    src: &[[u16; 3]],
    dst: &mut [[u16; 3]],
) {
    let n = src.len();
    let mut p = [[0.0; BLOCK]; 3];
    for (c, p) in p.iter_mut().enumerate() {
        look_up(&place[c], src, c, p);
    }
    let last = (curve.len() - 1) as f32;
    let (mut x, mut v) = ([0.0; BLOCK], [0.0; BLOCK]);
    for (c, m) in m.iter().enumerate() {
        for (((x, a), b), d) in x.iter_mut().zip(&p[0]).zip(&p[1]).zip(&p[2]) {
            let n = m[0] * a + m[1] * b + m[2] * d;
            *x = ((n - CURVE_LO) * CURVE_STEPS).clamp(0.0, last);
        }
        interpolate(curve, &x, n, &mut v);
        for (d, &v) in dst.iter_mut().zip(&v) {
            d[c] = round14(v);
        }
    }
}

impl Modern {
    /// [`Engine::render`] in bands of `rows` rows, each on its own thread. Every pixel is
    /// independent, so every split gives the same image.
    fn render_bands(&self, linear: &Image, rows: usize) -> Image {
        let mut out = Image::new(linear.width, linear.height);
        let line = linear.width * 3;
        let curves = self.curves.as_deref();
        // Gray mixes first and takes the master curve; color takes each channel's curve.
        let finish = |d: &mut [u16]| {
            if let Some(mix) = self.gray {
                let g = mix.apply(d);
                d.fill(curves.map_or(g, |t| t[0][usize::from(g)]));
            } else if let Some(t) = curves {
                for c in 0..3 {
                    d[c] = t[c][usize::from(d[c])];
                }
            }
        };
        par_bands(&mut out, rows, |y0, band| {
            let src = &linear.data[y0 * line..y0 * line + band.len()];
            let (src, dst) = (src.as_chunks::<3>().0, band.as_chunks_mut::<3>().0);
            // One loop per path, so the path is chosen once rather than for every pixel.
            match &*self.path {
                Path::Lut(luts) => {
                    for (s, d) in src.iter().zip(dst) {
                        for c in 0..3 {
                            d[c] = luts[c][usize::from(s[c].min(16383))];
                        }
                        finish(d);
                    }
                }
                Path::Matrix { place, m, curve } => {
                    for (s, d) in src.chunks(BLOCK).zip(dst.chunks_mut(BLOCK)) {
                        matrix_block(place, m, curve, s, d);
                        d.iter_mut().for_each(|d| finish(d));
                    }
                }
            }
        });
        out
    }
}

impl Engine for Modern {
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

    #[test]
    fn histogram_fit_matches_sorted_densities() {
        use crate::helpers::percentile_sorted_pct;
        let mut state = 12345u32;
        let mut pixels: Vec<_> = (0..10001)
            .map(|_| {
                std::array::from_fn(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    (state >> 18) as u16
                })
            })
            .collect();
        pixels.extend([[0; 3], [u16::MAX; 3]]);
        let mut clear = vec![[16383; 3]; 100];
        clear[..10].fill([123; 3]);
        for region in [vec![], vec![[0; 3]], clear, pixels] {
            for given in [None, Some([0.80, 0.55, 0.30])] {
                let base = given.unwrap_or_else(|| {
                    let keep = rebate::film_filter();
                    let mut film: Vec<_> = region.iter().copied().filter(|&p| keep(p)).collect();
                    if film.len() * 100 < region.len() {
                        film.clone_from(&region);
                    }
                    std::array::from_fn(|c| {
                        let mut v: Vec<_> = film.iter().map(|p| p[c]).collect();
                        v.sort_unstable();
                        let i = (v.len().saturating_sub(1) as f32 * 0.999) as usize;
                        (f32::from(*v.get(i).unwrap_or(&16383)) / 16383.0).max(1e-4)
                    })
                });
                let all: Vec<[f32; 3]> = region
                    .iter()
                    .map(|p| std::array::from_fn(|c| density(p[c], base[c])))
                    .collect();
                let mut image: Vec<_> = all
                    .iter()
                    .copied()
                    .filter(|p| p.iter().any(|&v| v > 0.06))
                    .collect();
                if image.len() * 10 <= all.len() {
                    image = all;
                }
                for clip in [0.05, 0.1, 0.5, 12.5] {
                    let fit = NegativeParams::analyze_regions(
                        std::slice::from_ref(&region),
                        given,
                        NegOutput::Flat,
                        clip,
                    );
                    assert_eq!(fit.base, base);
                    for c in 0..3 {
                        let mut d: Vec<_> = image.iter().map(|p| p[c]).collect();
                        d.sort_by(f32::total_cmp);
                        let lo = percentile_sorted_pct(&d, clip).unwrap_or_default();
                        let hi = percentile_sorted_pct(&d, 100.0 - clip)
                            .unwrap_or_default()
                            .max(lo + 0.05);
                        assert_eq!((fit.d_min[c], fit.d_max[c]), (lo, hi));
                    }
                }
            }
        }
    }

    /// Open light around the film (clipped, a fifth of the scan) must not become the base: the
    /// estimate comes from the film, where a patch of clear base shows.
    #[test]
    fn estimate_base_skips_clipped_open_light() {
        let base = [0.60f32, 0.26, 0.19];
        let px = |t: [f32; 3]| t.map(|v| (v * 16383.0).round() as u16);
        let mut pixels = vec![[16383u16; 3]; 2000];
        pixels.extend(std::iter::repeat_n(px(base), 200));
        for i in 0..7800 {
            let k = 10f32.powf(-(0.2 + 1.3 * i as f32 / 7800.0));
            pixels.push(px(base.map(|b| b * k)));
        }
        let est = NegativeParams::estimate_base(&pixels);
        for c in 0..3 {
            assert!((est[c] - base[c]).abs() < 0.005, "{est:?}");
        }
    }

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

    /// A negative whose densities run well past the fitted ranges: the Flat engine would clip
    /// it, so the ranges widen until no more than 0.01 % of samples clip, alike for every
    /// channel; a negative within the headroom keeps its ranges.
    #[test]
    fn flat_unclipped_widens_only_as_far_as_needed() {
        let neg = negative();
        let fit = NegativeParams::analyze(&neg, None, NegOutput::Flat, 0.1);
        let (once, _) = fit.flat_unclipped(&neg, Film::ColorNegative);
        let (same, kept) = once.flat_unclipped(&neg, Film::ColorNegative);
        assert_eq!(kept.widened, 1.0);
        assert_eq!(same, once);
        assert_eq!(kept.clipped, 0.0);
        // Ranges a third as wide as the film's: most of the scan falls outside them.
        let mut tight = fit.clone();
        for c in 0..3 {
            let mid = (fit.d_min[c] + fit.d_max[c]) / 2.0;
            let half = (fit.d_max[c] - fit.d_min[c]) / 6.0;
            tight.d_min[c] = mid - half;
            tight.d_max[c] = mid + half;
        }
        tight.crosstalk = 0.5;
        let (p, f) = tight.flat_unclipped(&neg, Film::ColorNegative);
        assert!(f.clipped_before > 0.3, "{}", f.clipped_before);
        assert!(f.widened > 2.0, "{}", f.widened);
        assert!(f.clipped <= FLAT_CLIP_SHARE, "{}", f.clipped);
        assert!(f.min >= 0.0 && f.max <= 1.0 && f.min < 0.1 && f.max > 0.9);
        let ratio: Vec<f32> = (0..3)
            .map(|c| (p.d_max[c] - p.d_min[c]) / (tight.d_max[c] - tight.d_min[c]))
            .collect();
        assert!(
            ratio.iter().all(|r| (r - f.widened).abs() < 1e-3),
            "{ratio:?}"
        );
        // The render clips no more than that.
        let out = Modern::new(p, None).render(&neg);
        let clipped = out.data.iter().filter(|&&v| v == 0 || v == 16383).count();
        assert!(clipped as f64 <= out.data.len() as f64 * FLAT_CLIP_SHARE);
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

    #[test]
    fn crosstalk_matrix_preserves_neutrals() {
        for strength in [0.0, 0.5, 1.0, MAX_CROSSTALK] {
            let m = crosstalk_matrix(strength);
            for row in m {
                assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-5, "{m:?}");
            }
        }
        let m = crosstalk_matrix(1.0);
        // Unmixing: each channel loses some of the others.
        for (r, row) in m.iter().enumerate() {
            assert!(row[r] > 1.0, "{m:?}");
            for (c, v) in row.iter().enumerate() {
                if c != r {
                    assert!(*v <= 0.0, "{m:?}");
                }
            }
        }
        assert_eq!(crosstalk_matrix(0.0)[0], [1.0, 0.0, 0.0]);
    }

    #[test]
    fn saturation_keeps_neutrals_and_scales_colors() {
        for s in [0.0, 0.5, 1.0, MAX_SATURATION] {
            for row in saturation_matrix(s) {
                assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-6);
            }
        }
        let neg = negative();
        let mut p = NegativeParams::analyze(
            &neg,
            Some([0.80, 0.55, 0.30]),
            NegOutput::Print { contrast: 1.0 },
            0.0,
        );
        assert!(p.color_matrix().is_none(), "plain lookup at saturation 1");
        let plain = Modern::new(p.clone(), None).render(&neg);
        p.saturation = 1.6;
        let rich = Modern::new(p.clone(), None).render(&neg);
        for x in 5..95 {
            let (a, b) = (plain.pixel(x, 0), rich.pixel(x, 0));
            for c in 0..3 {
                assert!((i32::from(a[c]) - i32::from(b[c])).abs() < 60, "x {x}");
            }
        }
        // A colored patch moves further from gray with more saturation and to gray at 0.
        let mid = neg.pixel(50, 0);
        let mut img = Image::new(1, 1);
        img.data.copy_from_slice(&[mid[0] / 2, mid[1], mid[2]]);
        let spread = |s: f32| {
            let q = NegativeParams {
                saturation: s,
                ..p.clone()
            };
            let px = Modern::new(q, None).render(&img).pixel(0, 0);
            i32::from(px[0]) - i32::from(px[1])
        };
        assert!(
            spread(1.6) > spread(1.0) + 200,
            "{} {}",
            spread(1.6),
            spread(1.0)
        );
        assert!(spread(0.0).abs() < 40, "{}", spread(0.0));
        // The direct pixel path agrees with the tables.
        let direct = p.develop_pixel(img.pixel(0, 0).map(f32::from), None);
        let table = Modern::new(p.clone(), None).render(&img).pixel(0, 0);
        for c in 0..3 {
            assert!((direct[c] * 16383.0 - f32::from(table[c])).abs() < 20.0);
        }
    }

    #[test]
    fn balance_gains_turn_back_into_the_balance() {
        let neg = negative();
        let mut p = NegativeParams::analyze(&neg, None, NegOutput::Flat, 0.1);
        p.balance = [0.05, -0.02, 0.11];
        let back = p.balance_for_log_gains(p.balance_log_gains());
        for c in 0..3 {
            assert!((back[c] - p.balance[c]).abs() < 1e-6);
        }
        // A positive balance is less of the channel: a gain under one.
        assert!(p.balance_log_gains()[2] < 0.0);
    }

    #[test]
    fn crosstalk_keeps_a_neutral_scene_neutral_and_separates_colors() {
        let neg = negative();
        let mut p = NegativeParams::analyze(
            &neg,
            Some([0.80, 0.55, 0.30]),
            NegOutput::Print { contrast: 1.0 },
            0.0,
        );
        let plain = Modern::new(p.clone(), None).render(&neg);
        p.crosstalk = 1.0;
        let out = Modern::new(p.clone(), None).render(&neg);
        for x in 5..95 {
            let (a, b) = (plain.pixel(x, 0), out.pixel(x, 0));
            for c in 0..3 {
                assert!(
                    (i32::from(a[c]) - i32::from(b[c])).abs() < 60,
                    "x {x}: {a:?} {b:?}"
                );
            }
        }
        // A colored patch: more red density than the neutral at the same green.
        let mut img = Image::new(1, 1);
        let mid = neg.pixel(50, 0);
        img.data.copy_from_slice(&[mid[0] / 2, mid[1], mid[2]]);
        let spread = |px: [u16; 3]| i32::from(px[0]) - i32::from(px[1]);
        let before = spread(
            Modern::new(
                NegativeParams {
                    crosstalk: 0.0,
                    ..p.clone()
                },
                None,
            )
            .render(&img)
            .pixel(0, 0),
        );
        let after = spread(Modern::new(p, None).render(&img).pixel(0, 0));
        assert!(after > before + 50, "{before} {after}");
    }

    #[test]
    fn neutral_balance_solves_a_known_cast_with_crosstalk() {
        let neg = negative();
        let mut p = NegativeParams::analyze(
            &neg,
            Some([0.80, 0.55, 0.30]),
            NegOutput::Print { contrast: 1.2 },
            0.0,
        );
        p.crosstalk = 1.0;
        let cast = [0.05, 0.0, -0.04];
        p.balance = cast;
        let patch = neg.pixel(60, 0).map(f32::from);
        p.balance = p.neutral_balance(patch);
        // The cast was all in red and blue, so solving it removes it.
        for c in 0..3 {
            assert!(p.balance[c].abs() < 0.004, "{:?}", p.balance);
        }
        let out = Modern::new(p, None).render(&neg).pixel(60, 0);
        let (mn, mx) = (*out.iter().min().unwrap(), *out.iter().max().unwrap());
        assert!(mx - mn <= 40, "still a cast: {out:?}");
    }

    #[test]
    fn modern_bands_match_one_pass() {
        use crate::pipeline::tests::{band_splits, noisy};
        let fit = NegativeParams::analyze(&negative(), None, NegOutput::Flat, 0.1);
        for (w, h) in [(37, 23), (1, 1), (3, 2), (2, 5)] {
            let img = noisy(w, h);
            for output in [NegOutput::Flat, NegOutput::Print { contrast: 1.4 }] {
                for crosstalk in [0.0, 1.0] {
                    for gray in [None, Some(GrayMix::Luminance), Some(GrayMix::Green)] {
                        let p = NegativeParams {
                            output,
                            crosstalk,
                            ..fit.clone()
                        };
                        let e = Modern::new(p, gray);
                        let whole = e.render_bands(&img, h);
                        for rows in band_splits(h) {
                            assert!(e.render_bands(&img, rows) == whole, "{w}x{h} rows {rows}");
                        }
                        assert!(e.render(&img) == whole, "{w}x{h}");
                    }
                }
            }
        }
    }

    /// The blocks of the matrix path give what each pixel worked out on its own gives.
    #[test]
    fn matrix_blocks_match_each_pixel() {
        use crate::pipeline::tests::noisy;
        let fit = NegativeParams::analyze(&negative(), None, NegOutput::Flat, 0.1);
        let mut img = noisy(311, 9);
        img.data[..6].copy_from_slice(&[0, 0, 0, u16::MAX, 16383, 0]);
        for output in [NegOutput::Flat, NegOutput::Print { contrast: 1.4 }] {
            let p = NegativeParams {
                output,
                crosstalk: 1.0,
                saturation: 1.3,
                ..fit.clone()
            };
            let Path::Matrix { place, m, curve } = Path::build(&p) else {
                panic!("crosstalk takes the matrix path");
            };
            let one = |s: &[u16; 3]| -> [u16; 3] {
                let n: [f32; 3] = std::array::from_fn(|c| place[c][usize::from(s[c].min(16383))]);
                m.map(|m| {
                    let n = m[0] * n[0] + m[1] * n[1] + m[2] * n[2];
                    let x = ((n - CURVE_LO) * CURVE_STEPS).clamp(0.0, (curve.len() - 1) as f32);
                    let i = (x as usize).min(curve.len() - 2);
                    let v = curve[i] + (curve[i + 1] - curve[i]) * (x - i as f32);
                    v.round().clamp(0.0, 16383.0) as u16
                })
            };
            let want: Vec<[u16; 3]> = img.data.as_chunks::<3>().0.iter().map(one).collect();
            let got = Modern::new(p, None).render(&img);
            assert!(got.data.as_chunks::<3>().0 == want, "{output:?}");
        }
    }

    fn same_tables(a: &Path, b: &Path) -> bool {
        match (a, b) {
            (Path::Lut(a), Path::Lut(b)) => a == b,
            (
                Path::Matrix { place, m, curve },
                Path::Matrix {
                    place: p2,
                    m: m2,
                    curve: c2,
                },
            ) => {
                let bits = |v: &[f32]| v.iter().map(|f| f.to_bits()).collect::<Vec<_>>();
                (0..3).all(|c| bits(&place[c]) == bits(&p2[c]))
                    && m == m2
                    && bits(curve) == bits(c2)
            }
            _ => false,
        }
    }

    /// Every parameter that feeds the tables, changed one at a time from `fit`.
    fn variants(fit: &NegativeParams) -> Vec<NegativeParams> {
        let mut out = vec![fit.clone()];
        for c in 0..3 {
            let mut p = fit.clone();
            p.base[c] *= 0.9;
            out.push(p);
            let mut p = fit.clone();
            p.d_min[c] += 0.01;
            out.push(p);
            let mut p = fit.clone();
            p.d_max[c] -= 0.01;
            out.push(p);
            let mut p = fit.clone();
            p.balance[c] = 0.02;
            out.push(p);
        }
        let mut p = fit.clone();
        p.exposure = 0.5;
        out.push(p);
        for output in [
            NegOutput::Print { contrast: 1.4 },
            NegOutput::Print { contrast: 1.5 },
        ] {
            out.push(NegativeParams {
                output,
                ..fit.clone()
            });
        }
        for crosstalk in [0.7, 1.0] {
            out.push(NegativeParams {
                crosstalk,
                ..fit.clone()
            });
        }
        out
    }

    #[test]
    fn cached_tables_are_the_ones_built_for_the_parameters() {
        let fit = NegativeParams::analyze(&negative(), None, NegOutput::Flat, 0.1);
        let params = variants(&fit);
        let keys: Vec<PathKey> = params.iter().map(PathKey::of).collect();
        for (i, k) in keys.iter().enumerate() {
            assert!(!keys[..i].contains(k), "variant {i} shares a key");
        }
        // Twice over, so the second round comes from the cache.
        for _ in 0..2 {
            for p in &params {
                let e = Modern::new(p.clone(), None);
                assert!(same_tables(&e.path, &Path::build(p)), "{p:?}");
            }
        }
        // Settings that do not feed the tables share them. A private cache, so tests running in
        // parallel cannot evict the entry between the two lookups.
        let mut on_roll = fit.clone();
        on_roll.join_roll("roll", 3, &fit, true);
        on_roll.rebate_base = true;
        let cache = PathCache::new();
        assert!(Arc::ptr_eq(&cache.get(&fit), &cache.get(&on_roll)));
    }

    /// Run with `cargo test --release -p flexdrum-imaging modern_tables_time -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore]
    fn modern_tables_time() {
        let fit = NegativeParams::analyze(&negative(), None, NegOutput::Flat, 0.1);
        for crosstalk in [0.0, 0.7] {
            let p = NegativeParams {
                crosstalk,
                output: NegOutput::Print { contrast: 1.4 },
                ..fit.clone()
            };
            let n = 20;
            let t = std::time::Instant::now();
            for _ in 0..n {
                std::hint::black_box(Path::build(&p));
            }
            let build = t.elapsed().as_secs_f64() * 1e6 / n as f64;
            Modern::new(p.clone(), None);
            let t = std::time::Instant::now();
            for _ in 0..n {
                std::hint::black_box(Modern::new(p.clone(), None));
            }
            let cached = t.elapsed().as_secs_f64() * 1e6 / n as f64;
            eprintln!("crosstalk {crosstalk}: build {build:.0} us, cached {cached:.2} us");
        }
    }

    #[test]
    fn develop_pixel_matches_the_engine() {
        let neg = negative();
        let fit = NegativeParams::analyze(&neg, None, NegOutput::Print { contrast: 1.3 }, 0.1);
        for crosstalk in [0.0, 1.0] {
            for gray in [None, Some(GrayMix::Luminance)] {
                let p = NegativeParams {
                    crosstalk,
                    exposure: 0.3,
                    balance: [0.02, 0.0, -0.03],
                    ..fit.clone()
                };
                let out = Modern::new(p.clone(), gray).render(&neg);
                for x in 0..100 {
                    let px = neg.pixel(x, 0);
                    let d = p.develop_pixel(px.map(f32::from), gray);
                    for c in 0..3 {
                        let e = f32::from(out.pixel(x, 0)[c]) / 16383.0;
                        assert!(
                            (d[c] - e).abs() < 2e-3,
                            "x {x}: {d:?} {:?}",
                            out.pixel(x, 0)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_matched_look_carries_to_roll_frames() {
        let fit =
            NegativeParams::analyze(&negative(), None, NegOutput::Print { contrast: 1.0 }, 0.1);
        let mut matched = fit.clone();
        matched.exposure = 0.4;
        matched.balance = [0.03, 0.0, -0.02];
        matched.crosstalk = 1.2;
        matched.output = NegOutput::Print { contrast: 1.5 };
        matched.d_max[0] = fit.d_min[0] + (fit.d_max[0] - fit.d_min[0]) * 1.2;
        // A frame of a roll with its own exposure: it takes the whole look, and the roll's
        // ranges move with its own.
        let mut frame = fit.clone();
        frame.exposure = -0.5;
        frame.join_roll("R1", 3, &fit, true);
        frame.take_look(&fit, &matched, 1.0);
        assert!((frame.exposure - 0.4).abs() < 1e-6);
        for (a, b) in frame.balance.iter().zip(matched.balance) {
            assert!((a - b).abs() < 1e-6);
        }
        assert!((frame.crosstalk - 1.2).abs() < 1e-6);
        assert_eq!(frame.output, NegOutput::Print { contrast: 1.5 });
        assert!((frame.d_max[0] - matched.d_max[0]).abs() < 1e-5);
        assert_eq!(frame.d_max[1], fit.d_max[1]);
        let roll = frame.roll.clone().unwrap();
        assert_eq!((roll.d_min, roll.d_max), (frame.d_min, frame.d_max));
        // Half way, and none of the way.
        let mut half = fit.clone();
        half.take_look(&fit, &matched, 0.5);
        assert!((half.exposure - 0.2).abs() < 1e-6 && (half.crosstalk - 0.6).abs() < 1e-6);
        let mut none = fit.clone();
        none.take_look(&fit, &matched, 0.0);
        assert_eq!(none.reference_match.take().unwrap().amount, 0.0);
        assert_eq!(none, fit);
        // A Flat frame keeps its output.
        let mut flat = NegativeParams {
            output: NegOutput::Flat,
            ..fit.clone()
        };
        flat.take_look(&fit, &matched, 1.0);
        assert_eq!(flat.output, NegOutput::Flat);
        // The tone sliders go with a Print match, and a Flat one leaves a Print frame's alone.
        matched.tone.shadows = 0.4;
        let mut print = fit.clone();
        print.take_look(&fit, &matched, 1.0);
        assert_eq!(print.tone, matched.tone);
        let flat_fit = NegativeParams {
            output: NegOutput::Flat,
            ..fit.clone()
        };
        let mut print = fit.clone();
        print.tone.shadows = 0.2;
        print.take_look(&flat_fit, &flat_fit, 1.0);
        assert_eq!(print.tone.shadows, 0.2);
    }

    #[test]
    fn the_strength_of_a_match_changes_later() {
        let near = |a: &NegativeParams, b: &NegativeParams| {
            let v = |p: &NegativeParams| {
                let NegOutput::Print { contrast } = p.output else {
                    panic!("Print")
                };
                let mut v = vec![p.exposure, p.crosstalk, contrast];
                v.extend(p.balance.iter().chain(&p.d_min).chain(&p.d_max));
                v
            };
            for (a, b) in v(a).into_iter().zip(v(b)) {
                assert!((a - b).abs() < 1e-5, "{a} {b}");
            }
        };
        let fit =
            NegativeParams::analyze(&negative(), None, NegOutput::Print { contrast: 1.0 }, 0.1);
        let mut matched = fit.clone();
        matched.exposure = 0.4;
        matched.balance = [0.03, 0.0, -0.02];
        matched.crosstalk = 1.2;
        matched.output = NegOutput::Print { contrast: 1.5 };
        matched.d_max[0] = fit.d_min[0] + (fit.d_max[0] - fit.d_min[0]) * 1.2;
        let mut p = fit.clone();
        assert!(!p.set_match_amount(0.5), "no match yet");
        p.take_look(&fit, &matched, 1.0);
        near(&p, &matched);
        assert!(!p.set_match_amount(1.0), "already 100 %");
        // Down in steps is the same as half of the match at once, and 0 is the start.
        assert!(p.set_match_amount(0.8) && p.set_match_amount(0.5));
        let mut half = fit.clone();
        half.take_look(&fit, &matched, 0.5);
        near(&p, &half);
        assert!(p.set_match_amount(0.0));
        near(&p, &fit);
        // An edit made after the match stays on top of it.
        assert!(p.set_match_amount(1.0));
        p.exposure += 0.25;
        p.set_match_amount(0.0);
        assert!((p.exposure - fit.exposure - 0.25).abs() < 1e-5);
        // Also an edit that the match, taken out, would push past the slider's end.
        p.set_match_amount(1.0);
        p.crosstalk = 0.1;
        p.set_match_amount(0.0);
        p.set_match_amount(1.0);
        assert!((p.crosstalk - 0.1).abs() < 1e-5, "{}", p.crosstalk);
        // A second match replaces the first: 0 is the frame before both.
        let mut twice = fit.clone();
        twice.take_look(&fit, &matched, 0.7);
        let first = twice.clone();
        twice.take_look(&first, &matched, 1.0);
        near(&twice, &matched);
        twice.set_match_amount(0.0);
        near(&twice, &fit);
        // A roll's frame gets its own tone sliders back.
        let mut frame = fit.clone();
        frame.tone.highlights = -0.4;
        frame.take_look(&fit, &matched, 1.0);
        assert_eq!(frame.tone.highlights, 0.0);
        frame.set_match_amount(0.0);
        assert!((frame.tone.highlights + 0.4).abs() < 1e-6);
        // It is stored with the setting, and other ranges end it.
        let back: NegativeParams = plist::from_value(&plist::to_value(&p).unwrap()).unwrap();
        assert_eq!(back, p);
        p.take_ranges(fit.d_min, fit.d_max, fit.gray_line);
        assert_eq!(p.reference_match, None);
    }

    #[test]
    fn settings_without_the_new_keys_still_load() {
        let p = NegativeParams::analyze(&negative(), None, NegOutput::Flat, 0.1);
        let mut v = plist::to_value(&p).unwrap();
        let d = v.as_dictionary_mut().unwrap();
        for k in ["Crosstalk", "BaseFromRebate", "Roll"] {
            d.remove(k);
        }
        let back: NegativeParams = plist::from_value(&v).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn each_output_has_its_fit_clip() {
        assert_eq!(NegOutput::Flat.fit_clip(), 0.1);
        assert_eq!(NegOutput::Print { contrast: 1.0 }.fit_clip(), 0.5);
        assert_eq!(NegOutput::Print { contrast: 2.0 }.fit_clip(), 0.5);
    }

    /// Net densities of a scene on the film's gray line, with a blue sky at its dense end, as
    /// linear samples over [`LEVEL_BASE`]. Rows of 100, 70 of them gray.
    fn sky_scene() -> Vec<[u16; 3]> {
        let mut px = Vec::new();
        for y in 0..100 {
            for x in 0..100 {
                let d = if x < 70 {
                    let g = 0.1 + (x * 100 + y) as f32 / 7000.0;
                    [0.90 * g, g, 1.15 * g - 0.04]
                } else {
                    let g = 1.0 + 0.1 * y as f32 / 100.0;
                    [0.90 * g - 0.16, g, 1.15 * g + 0.10]
                };
                px.push(linear(d));
            }
        }
        px
    }

    const LEVEL_BASE: [f32; 3] = [0.70, 0.45, 0.22];

    fn linear(net: [f32; 3]) -> [u16; 3] {
        std::array::from_fn(|c| (LEVEL_BASE[c] * 10f32.powf(-net[c]) * 16383.0).round() as u16)
    }

    fn leveled(regions: &[Vec<[u16; 3]>], output: NegOutput) -> (NegativeParams, NegativeParams) {
        let clip = output.fit_clip();
        let before = NegativeParams::analyze_regions(regions, Some(LEVEL_BASE), output, clip);
        let mut after = before.clone();
        after.level_grays(regions);
        assert!(after.gray_line);
        (before, after)
    }

    fn tint(p: &NegativeParams, net: [f32; 3]) -> f32 {
        let px = linear(net);
        let n: [f32; 3] = std::array::from_fn(|c| p.place(px[c], c));
        (n[0] - n[1]).abs().max((n[2] - n[1]).abs())
    }

    const PRINT: NegOutput = NegOutput::Print { contrast: 1.0 };

    /// Whites down brings back film denser than the fit's white, which Print clips.
    #[test]
    fn whites_down_recovers_clipped_highlights() {
        let mut p = NegativeParams::analyze(&negative(), None, PRINT, 0.1);
        assert_eq!((p.curve(1.05), p.curve(1.2)), (1.0, 1.0));
        p.tone.whites = -1.0;
        assert!(p.curve(1.05) < p.curve(1.2) && p.curve(1.2) < 1.0);
        // Flat has no tone sliders.
        p.output = NegOutput::Flat;
        let plain = NegativeParams {
            tone: PrintTone::default(),
            ..p.clone()
        };
        assert_eq!(p.curve(0.9), plain.curve(0.9));
    }
    const MIDDLE_GRAY: [f32; 3] = [0.54, 0.60, 0.65];

    #[test]
    fn flat_ranges_only_grow_onto_the_gray_line() {
        let regions = [sky_scene()];
        let (before, flat) = leveled(&regions, NegOutput::Flat);
        for c in 0..3 {
            assert!(flat.d_min[c] <= before.d_min[c] + 1e-5, "{flat:?}");
            assert!(flat.d_max[c] >= before.d_max[c] - 1e-5, "{flat:?}");
        }
        assert!(tint(&flat, MIDDLE_GRAY) < tint(&before, MIDDLE_GRAY) / 2.0);
        let (before, print) = leveled(&regions, PRINT);
        assert_eq!(
            (print.d_min[1], print.d_max[1]),
            (before.d_min[1], before.d_max[1]),
            "Print keeps its brightness"
        );
    }

    #[test]
    fn flat_keeps_the_clear_film_above_black() {
        let regions = [sky_scene()];
        let rebate = |output| {
            let (mut p, _) = leveled(&regions, output);
            p.keep_rebate();
            p.level_grays(&regions);
            p.develop_pixel(linear([0.0; 3]).map(f32::from), None)
        };
        assert!(rebate(NegOutput::Flat).iter().all(|&v| v > 0.03));
        assert!(rebate(PRINT).iter().all(|&v| v < 0.03));
    }

    /// The holder around a negative clips to white instead of taking most of the output range.
    #[test]
    fn flat_unclipped_makes_no_room_for_the_holder() {
        let film = negative();
        let mut img = Image::new(100, 40);
        for y in 0..40 {
            let row = &mut img.data[y * 300..][..300];
            match y {
                0..10 | 30.. => row.fill(40),
                _ => row.copy_from_slice(&film.data),
            }
        }
        let fit = NegativeParams::analyze(&film, None, NegOutput::Flat, 0.1);
        let (p, f) = fit.flat_unclipped(&img, Film::ColorNegative);
        assert!(f.widened < 1.05, "{}", f.widened);
        assert_eq!(p.develop_pixel([40.0; 3], None), [1.0; 3]);
        // On black-and-white film the same area can be a dense sky, so it gets its room.
        let (p, f) = fit.flat_unclipped(&img, Film::BwNegative);
        assert!(f.widened > 1.5, "{}", f.widened);
        assert!(p.develop_pixel([40.0; 3], None).iter().all(|&v| v < 1.0));
    }

    #[test]
    fn print_limits_the_stretch_of_flat_negatives_only() {
        let fit = |range: f32, output| NegativeParams {
            d_min: [0.03, 0.07, 0.01],
            d_max: [0.03 + range * 0.9, 0.07 + range, 0.01 + range * 1.15],
            ..NegativeParams::analyze(&negative(), None, output, 0.5)
        };
        let print = NegOutput::Print { contrast: 1.0 };
        let limited = |p: &NegativeParams| {
            let mut p = p.clone();
            p.limit_stretch();
            p
        };
        let flat_scene = fit(0.67, print);
        let after = limited(&flat_scene);
        assert!((after.d_max[1] - after.d_min[1] - MIN_PRINT_RANGE).abs() < 1e-5);
        for c in 0..3 {
            let mid = |p: &NegativeParams| p.d_min[c] + p.d_max[c];
            let range = |p: &NegativeParams| p.d_max[c] - p.d_min[c];
            assert!((mid(&after) - mid(&flat_scene)).abs() < 1e-5);
            assert!((range(&after) / range(&flat_scene) - 0.9 / 0.67).abs() < 1e-4);
        }
        for same in [fit(1.2, print), fit(0.67, NegOutput::Flat)] {
            assert_eq!(limited(&same), same);
        }
    }

    /// The holder's opaque areas and a tiny crop beside the picture do not move the gray line.
    #[test]
    fn opaque_areas_and_tiny_regions_leave_the_gray_line() {
        let scene = sky_scene();
        let (before, alone) = leveled(std::slice::from_ref(&scene), PRINT);
        let mut masked = scene.clone();
        masked.extend(vec![[8, 6, 4]; 2000]);
        for regions in [vec![masked], vec![scene.clone(), scene[..20].to_vec()]] {
            let mut p = before.clone();
            p.level_grays(&regions);
            assert!(p.gray_line);
            for c in [0, 2] {
                assert!(
                    (p.d_max[c] - alone.d_max[c]).abs() < 0.03,
                    "{p:?} {alone:?}"
                );
            }
        }
    }

    /// Every column of a picture is sampled, whatever its size.
    #[test]
    fn gray_samples_scatter_over_the_picture() {
        for (w, h) in [(1024, 683), (610, 1024), (1000, 1000)] {
            let px: Vec<[u16; 3]> = (0..w * h).map(|i| [(i % w) as u16; 3]).collect();
            let picked = scattered(&[px]);
            assert_eq!(picked.len(), GRAY_SAMPLES);
            let mut tenths = [0; 10];
            for p in picked {
                tenths[usize::from(p[0]) * 10 / w] += 1;
            }
            assert!(tenths.iter().all(|n| (300..500).contains(n)), "{tenths:?}");
        }
    }

    /// A balance that took out the cast of an old fit does not take it out twice.
    #[test]
    fn a_balance_over_old_ranges_is_converted() {
        let (mut old, new) = leveled(&[sky_scene()], PRINT);
        let px = linear(MIDDLE_GRAY).map(f32::from);
        old.balance = old.neutral_balance(px);
        assert!(old.balance[2].abs() > 0.03, "{old:?}");

        let mut p = old.clone();
        p.join_roll("R1", 2, &new, true);
        assert_eq!((p.d_min, p.d_max), (new.d_min, new.d_max));
        assert!(tint(&p, MIDDLE_GRAY) < 0.02, "{p:?}");
        // The same kind of fit keeps the balance as it is, and none stays none.
        let converted = p.balance;
        p.follow_roll(true, &new);
        assert_eq!(p.balance, converted);
        old.balance = [0.0; 3];
        old.take_ranges(new.d_min, new.d_max, true);
        assert_eq!(old.balance, [0.0; 3]);
    }

    /// An old fit that took in the holder has its middle past the picture. The balance keeps what
    /// was gray in the picture, and comes back when the old ranges do.
    #[test]
    fn a_balance_over_ranges_with_the_holder_is_converted_in_the_picture() {
        let (mut old, new) = leveled(&[sky_scene()], PRINT);
        old.d_max = [2.5, 2.6, 2.6];
        old.balance = old.neutral_balance(linear(MIDDLE_GRAY).map(f32::from));
        let mut p = old.clone();
        p.take_ranges(new.d_min, new.d_max, true);
        assert!(tint(&p, MIDDLE_GRAY) < 0.03, "{p:?}");
        p.take_ranges(old.d_min, old.d_max, false);
        for c in 0..3 {
            assert!((p.balance[c] - old.balance[c]).abs() < 1e-4, "{p:?}");
        }
    }
}
