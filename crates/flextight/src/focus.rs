//! Autofocus for final scans (`FocusCorrection` 0x3a1cce, `CalcFocus` 0x395264;
//! docs/re/scanner-lifecycle.md §4.7). The sweep's I/O is [`crate::scanner::Scanner::focus_sweep`];
//! this module holds the geometry and the arithmetic, which test without a scanner.
//!
//! FlexColor's sweep, all **confirmed** except where noted: set the window at 2167.4666 dpi with
//! both carriages `R/2` steps past their planned positions, start the sweep with SCAN (6, 8)
//! (**inferred**: the firmware then steps both carriages 50 steps back per line on one drum
//! line), read `R/50` lines and score each. The best line `b` gives the correction
//! `(n/2 - b) * 50`, added to both carriage targets of the scan.

use serde::{Deserialize, Serialize};

/// Carriage steps between two sweep lines.
pub const STEP: i32 = 50;
/// Window resolution of the sweep (`FocusCorrection`), in dpi.
pub const SWEEP_DPI: f32 = 2167.4666;
/// Shortest integration time of a sweep line.
pub const MIN_INTEGRATION: u32 = 2600;
/// A sweep window narrower than this is not focused.
pub const MIN_WIDTH: u32 = 81;
/// Width of the scored span, centered in the line (`CalcFocus`).
pub const SPAN_CM: f32 = 5.5;
/// Flexdrum's guard against a sweep over film with no detail: the smoothed peak must beat the
/// sweep's median by this factor, or the scan keeps its planned focus. FlexColor has none.
pub const MIN_PEAK_RATIO: f64 = 1.15;
/// Lines averaged on each side of a line before the peak is looked for: a real focus curve
/// spans thousands of steps, line-to-line noise does not.
const SMOOTH_HALF: usize = 4;
/// How far the smoothed peak must stand above the median, in standard errors of a smoothed
/// score. Without it the best of 400 noisy lines passes [`MIN_PEAK_RATIO`] by chance (seen on
/// an 848, 2026-12-09, sweeping a dark line: scores 29 to 107 around 72). A real sweep of film
/// on the 848 rose from 0.7 to a smoothed peak of 6.8.
const MIN_PEAK_SIGMAS: f64 = 8.0;

/// What autofocus did for a scan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FocusUse {
    /// Not asked for, or not applicable (preview, reflective).
    #[default]
    Off,
    /// The sweep found a peak: both carriages moved by this many steps.
    Corrected(i32),
    /// The sweep ran but found no clear peak; the scan kept its planned focus.
    NoPeak,
}

/// A focus sweep's scores, one per line, and the correction they give.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sweep {
    pub scores: Vec<f64>,
    /// Steps to add to both carriages; None when no clear peak (see [`best_offset`]).
    pub offset: Option<i32>,
    /// Carriage steps the sweep covered, centered on the planned focus.
    pub range: u32,
}

impl Sweep {
    /// Lens position of line `i` against the planned focus, in carriage steps: the sweep starts
    /// `range / 2` past it and steps back [`STEP`] a line.
    pub fn line_offset(&self, i: usize) -> i32 {
        (self.range / 2) as i32 - STEP * i as i32
    }
}

/// Sweep range in carriage steps (`GetAutoFocusRange`): 20000 at 800 dpi or more, else twice
/// the room both carriages have above 5000 steps, at most 20000.
pub fn sweep_range(dpi: f32, ccd_pos: u32, optic_pos: u32) -> u32 {
    if dpi >= 800.0 {
        20000
    } else {
        2 * ccd_pos
            .saturating_sub(5000)
            .min(optic_pos.saturating_sub(5000))
            .min(20000)
    }
}

/// Sweep lines for a range: one per [`STEP`].
pub fn sweep_lines(range: u32) -> u32 {
    range / STEP as u32
}

/// Sharpness of one raw sweep line (`CalcFocus`): the sum of squared neighbor differences of
/// luma over the centered [`SPAN_CM`], normalized by the span's contrast squared, so exposure
/// does not change it. `rgb` is interleaved RGB without the dark reference pixels; `px_per_cm`
/// is the line's pixel density on the film. A line with no contrast scores 0.
pub fn focus_score(rgb: &[u16], px_per_cm: f32) -> f64 {
    let luma: Vec<f64> = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]))
        .collect();
    let span = ((SPAN_CM * px_per_cm).round() as usize).clamp(2.min(luma.len()), luma.len());
    let start = (luma.len() - span) / 2;
    let p = &luma[start..start + span];
    let (lo, hi) = p
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let range = hi - lo;
    if p.len() < 2 || range <= 0.0 {
        return 0.0;
    }
    let s: f64 = p.windows(2).map(|w| ((w[0] - w[1]) / 64.0).powi(2)).sum();
    s / (range / 64.0).powi(2)
}

/// Best line of a sweep, as FlexColor picks it: the highest score, rejected when it sits on
/// the first two or last two lines (the peak may lie outside the sweep).
pub fn best_line(scores: &[f64]) -> Option<usize> {
    let n = scores.len();
    let b = scores
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))?
        .0;
    (1 < b && b + 2 < n).then_some(b)
}

/// `scores` averaged over [`SMOOTH_HALF`] lines on each side (fewer at the ends).
fn smoothed(scores: &[f64]) -> Vec<f64> {
    (0..scores.len())
        .map(|i| {
            let s = &scores[i.saturating_sub(SMOOTH_HALF)..(i + SMOOTH_HALF + 1).min(scores.len())];
            s.iter().sum::<f64>() / s.len() as f64
        })
        .collect()
}

fn median(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_unstable_by(f64::total_cmp);
    s[s.len() / 2]
}

/// Correction for a sweep of `scores`, in carriage steps, added to both carriage targets. The
/// FlexColor rule `(n/2 - b) * 50` on the best line `b`, found on the scores smoothed over
/// [`SMOOTH_HALF`] lines a side and refined to a fraction of a line by a parabola through it
/// and its neighbors. None when the peak is at an edge of the sweep, or does not stand
/// [`MIN_PEAK_RATIO`] above the median and clear of the line-to-line noise (flat film, blank
/// frame, no detail, or no light).
pub fn best_offset(scores: &[f64]) -> Option<i32> {
    let n = scores.len();
    if n < 2 * SMOOTH_HALF + 5 {
        return None;
    }
    let smooth = smoothed(scores);
    let b = smooth
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))?
        .0;
    if b <= SMOOTH_HALF || b + SMOOTH_HALF + 1 >= n {
        return None;
    }
    let level = median(&smooth);
    // Line-to-line noise: the robust spread of each score around its smoothed neighborhood.
    let residuals: Vec<f64> = scores
        .iter()
        .zip(&smooth)
        .map(|(s, m)| (s - m).abs())
        .collect();
    let sigma = 1.4826 * median(&residuals);
    let error = sigma / ((2 * SMOOTH_HALF + 1) as f64).sqrt();
    let peak = smooth[b];
    if !(peak > 0.0 && peak >= level * MIN_PEAK_RATIO && peak - level >= MIN_PEAK_SIGMAS * error) {
        return None;
    }
    let (l, c, r) = (smooth[b - 1], smooth[b], smooth[b + 1]);
    let curve = l - 2.0 * c + r;
    let frac = if curve < 0.0 {
        (0.5 * (l - r) / curve).clamp(-0.5, 0.5)
    } else {
        0.0
    };
    let n = scores.len() as f64;
    Some(((n / 2.0 - (b as f64 + frac)) * f64::from(STEP)).round() as i32)
}

/// Drum position of a sweep over the film line `y_cm` from the frame's first line: the drum
/// does not move during a sweep, so the window's drum field says where it looks and its `y`
/// is 0 (`FocusCorrection`, FlexColor.dll 4.8.9.1 0x70354ea2:
/// `drumStart + line * 25.4 / dpi * steps_per_mm`).
pub fn sweep_drum_pos(drum_start: u32, y_cm: f32, steps_per_mm: u32) -> u32 {
    let steps = (y_cm.max(0.0) * 10.0 * steps_per_mm as f32).round() as u32;
    drum_start.saturating_add(steps)
}

/// Adds a focus correction to a carriage position, kept within the step counter.
pub fn shift(pos: u32, by: i32) -> u32 {
    pos.saturating_add_signed(by)
}

/// Pixels per cm on the film of a line at `take_one_dpi` binned by `take`.
pub fn px_per_cm(take_one_dpi: f32, take: u8) -> f32 {
    take_one_dpi / f32::from(take.max(1)) / 2.54
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line of `n` pixels with a sharp edge every 8 pixels, blurred by a box of `r` pixels.
    fn bars(n: usize, r: usize) -> Vec<u16> {
        let sharp: Vec<f64> = (0..n)
            .map(|i| if (i / 8) % 2 == 0 { 2000.0 } else { 12000.0 })
            .collect();
        (0..n)
            .flat_map(|i| {
                let (a, b) = (i.saturating_sub(r), (i + r + 1).min(n));
                let v = sharp[a..b].iter().sum::<f64>() / (b - a) as f64;
                [v as u16; 3]
            })
            .collect()
    }

    #[test]
    fn sharper_lines_score_higher_and_exposure_does_not_matter() {
        let ppc = px_per_cm(3200.0, 1);
        let s0 = focus_score(&bars(4000, 0), ppc);
        let s2 = focus_score(&bars(4000, 2), ppc);
        let s5 = focus_score(&bars(4000, 5), ppc);
        assert!(s0 > s2 && s2 > s5, "{s0} {s2} {s5}");
        let dim: Vec<u16> = bars(4000, 2).iter().map(|v| v / 2).collect();
        let sd = focus_score(&dim, ppc);
        assert!((sd - s2).abs() / s2 < 0.01, "{sd} vs {s2}");
        assert_eq!(focus_score(&[5000; 300], ppc), 0.0);
        assert_eq!(focus_score(&[], ppc), 0.0);
    }

    #[test]
    fn score_uses_the_centered_span_only() {
        // At 3200 dpi 5.5 cm is 6929 pixels of 7992: detail in the outer 500 pixels is ignored.
        let ppc = px_per_cm(3200.0, 1);
        let mut line = vec![8000u16; 7992 * 3];
        for (i, v) in line.iter_mut().enumerate().take(400 * 3) {
            *v = if (i / 3) % 2 == 0 { 1000 } else { 15000 };
        }
        line[4000 * 3..4001 * 3].fill(9000);
        let edge_only = focus_score(&line, ppc);
        let mut centered = line.clone();
        centered[..400 * 3].fill(8000);
        assert_eq!(edge_only, focus_score(&centered, ppc));
    }

    /// Scores of a sweep of `n` lines peaking at fractional line `peak`.
    fn curve(n: usize, peak: f64) -> Vec<f64> {
        (0..n)
            .map(|i| 1.0 + 4.0 / (1.0 + ((i as f64 - peak) / 6.0).powi(2)))
            .collect()
    }

    #[test]
    fn offset_follows_flexcolor_and_refines_between_lines() {
        // Peak on line 150 of 400: (200 - 150) * 50.
        assert_eq!(best_offset(&curve(400, 150.0)), Some(2500));
        assert_eq!(best_offset(&curve(400, 200.0)), Some(0));
        assert_eq!(best_offset(&curve(400, 260.0)), Some(-3000));
        // Between lines: within a few steps of the true peak.
        let off = best_offset(&curve(400, 150.4)).unwrap();
        assert!((off - 2480).abs() <= 5, "{off}");
    }

    #[test]
    fn edges_and_flat_sweeps_give_no_correction() {
        assert_eq!(best_offset(&curve(400, 1.0)), None);
        assert_eq!(best_offset(&curve(400, 398.0)), None);
        assert_eq!(best_offset(&[3.0; 400]), None);
        assert_eq!(best_offset(&[0.0; 400]), None);
        assert_eq!(best_offset(&[]), None);
        // Noise around a flat level: the best line barely beats the median.
        let noisy: Vec<f64> = (0..400)
            .map(|i| 2.0 + 0.1 * ((i * 37) % 7) as f64 / 7.0)
            .collect();
        assert_eq!(best_offset(&noisy), None);
    }

    /// `n` scores of about `level` with noise of about `spread` (a fixed pseudo-random sequence).
    fn noise(n: usize, level: f64, spread: f64) -> Vec<f64> {
        let mut x = 0x2545_f491_u64;
        (0..n)
            .map(|_| {
                // Sum of four uniforms: roughly normal, standard deviation about `spread`.
                let mut s = 0.0;
                for _ in 0..4 {
                    x = x
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    s += (x >> 11) as f64 / (1u64 << 53) as f64 - 0.5;
                }
                level + s * spread * 1.73
            })
            .collect()
    }

    #[test]
    fn noisy_flat_sweeps_give_no_correction() {
        // As on an 848 sweeping a dark line: 400 lines of about 72, from 29 to 107. The single
        // best line beats the median by far more than MIN_PEAK_RATIO.
        let flat = noise(400, 72.0, 12.0);
        let b = best_line(&flat).unwrap();
        assert!(flat[b] > 1.3 * median(&flat), "{}", flat[b]);
        assert_eq!(best_offset(&flat), None);
    }

    #[test]
    fn a_real_peak_is_found_through_noise() {
        // A focus curve over the noise: within a line of the true peak.
        let scores: Vec<f64> = curve(400, 150.0)
            .iter()
            .zip(noise(400, 0.0, 0.3))
            .map(|(c, e)| 10.0 * c + e)
            .collect();
        let off = best_offset(&scores).unwrap();
        assert!((off - 2500).abs() <= STEP, "{off}");
    }

    #[test]
    fn range_is_20000_steps_from_800_dpi_and_bounded_by_the_carriages_below() {
        assert_eq!(sweep_range(3200.0, 300_000, 500_000), 20000);
        assert_eq!(sweep_range(800.0, 6000, 6000), 20000);
        assert_eq!(sweep_range(700.0, 300_000, 500_000), 40000);
        assert_eq!(sweep_range(700.0, 9000, 500_000), 8000);
        assert_eq!(sweep_range(700.0, 4000, 500_000), 0);
        assert_eq!(sweep_lines(20000), 400);
    }

    #[test]
    fn the_sweep_looks_at_its_line_through_the_drum_position() {
        // The 60x60 crop of 2026-12-09 on an 848: line 1121 + 2079 / 2 at 3200 dpi, from the
        // drum start 15500 at 1134 steps per mm.
        let y_cm = (1121.0 + 2079.0 / 2.0) * 2.54 / 3200.0;
        assert_eq!(sweep_drum_pos(15500, y_cm, 1134), 34947);
        assert_eq!(sweep_drum_pos(15500, 0.0, 1134), 15500);
        assert_eq!(sweep_drum_pos(15500, -1.0, 1134), 15500);
    }

    #[test]
    fn shift_stays_in_range() {
        assert_eq!(shift(1000, -400), 600);
        assert_eq!(shift(100, -400), 0);
        assert_eq!(shift(1000, 250), 1250);
    }
}
