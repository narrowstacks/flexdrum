//! Dark/white calibration math (docs/re/scan-flow.md §4, scanner-lifecycle.md §4).
//! Arrays are per raw sample: `(pixel * 3 + channel)` over the full raw line, dark pixels included.

/// Per-sample dark level: integer mean of lines 6 .. n-4 (`DarkCalibration` 0x3a23cc).
pub fn dark_average(lines: &[Vec<u16>]) -> Vec<i32> {
    let n = lines.len();
    let used: Vec<&Vec<u16>> = if n > 10 {
        lines[6..n - 4].iter().collect()
    } else {
        lines.iter().collect()
    };
    average(&used).into_iter().map(|v| v as i32).collect()
}

/// Per-sample white level: float mean of lines 6 .. n (`WhiteCalibration` 0x3a7704).
pub fn white_average(lines: &[Vec<u16>]) -> Vec<f32> {
    let used: Vec<&Vec<u16>> = if lines.len() > 6 {
        lines[6..].iter().collect()
    } else {
        lines.iter().collect()
    };
    average(&used)
}

fn average(lines: &[&Vec<u16>]) -> Vec<f32> {
    let Some(first) = lines.first() else {
        return Vec::new();
    };
    let mut acc = vec![0f64; first.len()];
    for l in lines {
        for (a, &v) in acc.iter_mut().zip(l.iter()) {
            *a += f64::from(v);
        }
    }
    acc.into_iter()
        .map(|a| (a / lines.len() as f64) as f32)
        .collect()
}

/// Dark sanity flags as FlexColor computes them: 1 if min < 3, 2 if max > 800 (past `special` samples).
pub fn dark_status(dark: &[i32], special_samples: usize) -> u8 {
    DarkRange::of(dark, special_samples).status()
}

/// A quarter of full scale (16383), five times FlexColor's 800: a light leak or a fault, not drift.
pub const DARK_BROKEN_MIN: i32 = 4096;

/// The lowest and highest dark level past the dark reference pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DarkRange {
    pub min: i32,
    pub max: i32,
}

impl DarkRange {
    pub fn of(dark: &[i32], special_samples: usize) -> DarkRange {
        let tail = &dark[special_samples.min(dark.len())..];
        let (min, max) = tail
            .iter()
            .fold((i32::MAX, i32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        DarkRange { min, max }
    }

    /// FlexColor's flags: 0 in range, 1 too dark (min < 3), 2 too bright (max > 800).
    pub fn status(self) -> u8 {
        if self.max > 800 {
            2
        } else if self.min < 3 {
            1
        } else {
            0
        }
    }
}

/// What to do with a dark calibration after the retry (#246).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DarkVerdict {
    Ok,
    /// Out of FlexColor's range: scan on with a warning, as FlexColor does.
    Warn(String),
    /// Grossly broken ([`DARK_BROKEN_MIN`]): refuse the scan.
    Fail(String),
}

pub fn dark_verdict(range: DarkRange) -> DarkVerdict {
    let DarkRange { min, max } = range;
    if max >= DARK_BROKEN_MIN {
        DarkVerdict::Fail(format!(
            "dark calibration broken (max {max}, want 3..=800): light reaches the CCD in the dark \
             read, or the scanner has a fault"
        ))
    } else if range.status() != 0 {
        DarkVerdict::Warn(format!(
            "dark calibration out of range after retry (min {min} max {max}, want 3..=800)"
        ))
    } else {
        DarkVerdict::Ok
    }
}

/// A holder read whose open-light level is below this share of the last good read's is suspect
/// (#321): the lamp, the read position or the line was off.
pub const HOLDER_WHITE_MIN_RATIO: f32 = 0.5;

/// Whether a holder read's open-light level `white` is suspiciously low next to `reference`, the
/// last good read's. No reference, no judgment.
pub fn holder_white_low(white: u16, reference: Option<u16>) -> bool {
    reference.is_some_and(|r| f32::from(white) < f32::from(r) * HOLDER_WHITE_MIN_RATIO)
}

/// Gain table and pedestal (`FinishDarkAndWhiteCalibration` 0x39b79c).
#[derive(Clone, Debug, PartialEq)]
pub struct Gains {
    pub dark: Vec<i32>,
    /// Gain x 10000 per sample.
    pub gain: Vec<i32>,
    pub pedestal: i32,
}

impl Gains {
    /// `target` is the value open film base maps to. FlexColor uses 17406 on a 16383 scale
    /// (about 106 %, clipping); a lower target keeps highlight headroom.
    pub fn new(dark: Vec<i32>, white: &[f32], target: f32, pedestal: i32) -> Gains {
        let gain = white
            .iter()
            .zip(dark.iter())
            .map(|(&w, &d)| {
                let w = w - d as f32;
                if w >= 1.0 {
                    (target * 10000.0 / w) as i32
                } else {
                    10000
                }
            })
            .collect();
        Gains {
            dark,
            gain,
            pedestal,
        }
    }

    /// Identity correction, for diagnostics.
    pub fn unity(samples: usize) -> Gains {
        Gains {
            dark: vec![0; samples],
            gain: vec![10000; samples],
            pedestal: 0,
        }
    }
}

/// Peak over the central part of a line, as the exposure loop measures it.
pub fn central_peak(line: &[u16]) -> u16 {
    let half = line.len() / 2;
    let span = (line.len() * 0xC000) >> 17; // FlexColor: width*3*0xC000 >> 17 of width*3 samples
    let lo = half.saturating_sub(span);
    let hi = (half + span).min(line.len());
    line[lo..hi].iter().copied().max().unwrap_or(0)
}

/// Shutter percentage after a too-bright line (`AdjustIntegrationTime` 0x39e2fe):
/// returns None while still saturated (peak >= 15251) and the caller should add 5 %.
pub fn next_shutter(shutter: u8, peak: u16) -> Option<u8> {
    if peak >= 0x3B93 {
        return None;
    }
    if peak >= 0x399E {
        return Some(shutter);
    }
    let v = ((100.0 - f32::from(shutter)) * 15000.0 / f32::from(peak.max(1))).min(100.0);
    Some(100 - v.round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_maps_white_to_target() {
        let g = Gains::new(vec![100, 100], &[8303.0, 0.0], 17406.0, 35);
        assert_eq!(g.gain[0], (17406.0f32 * 10000.0 / 8203.0) as i32);
        assert_eq!(g.gain[1], 10000);
    }

    #[test]
    fn dark_uses_middle_lines() {
        let mut lines = vec![vec![1000u16; 3]; 6];
        lines.extend(vec![vec![50u16; 3]; 20]);
        lines.extend(vec![vec![9000u16; 3]; 4]);
        assert_eq!(dark_average(&lines), vec![50, 50, 50]);
    }

    #[test]
    fn dark_past_the_retry_warns_unless_grossly_broken() {
        let range = |min, max| DarkRange { min, max };
        assert_eq!(dark_verdict(range(100, 300)), DarkVerdict::Ok);
        assert!(matches!(dark_verdict(range(0, 300)), DarkVerdict::Warn(_)));
        assert!(matches!(
            dark_verdict(range(100, 1200)),
            DarkVerdict::Warn(_)
        ));
        let DarkVerdict::Warn(w) = dark_verdict(range(100, DARK_BROKEN_MIN - 1)) else {
            panic!("just under the boundary warns");
        };
        assert!(w.contains("max 4095"), "{w}");
        assert!(matches!(
            dark_verdict(range(100, DARK_BROKEN_MIN)),
            DarkVerdict::Fail(_)
        ));
        assert!(matches!(
            dark_verdict(range(16000, 16383)),
            DarkVerdict::Fail(_)
        ));
    }

    #[test]
    fn dark_range_skips_the_reference_pixels() {
        let dark = [5000, 0, 120, 130, 125];
        assert_eq!(DarkRange::of(&dark, 2), DarkRange { min: 120, max: 130 });
        assert_eq!(dark_status(&dark, 2), 0);
        assert_eq!(dark_status(&dark, 1), 1);
        assert_eq!(dark_status(&dark, 0), 2);
    }

    #[test]
    fn a_holder_white_under_half_the_last_good_one_is_low() {
        // The Dec 8 log: 15740, then 4912, then 15756.
        assert!(holder_white_low(4912, Some(15740)));
        assert!(!holder_white_low(15756, Some(15740)));
        assert!(!holder_white_low(7870, Some(15740)));
        assert!(holder_white_low(7869, Some(15740)));
        assert!(!holder_white_low(4912, None));
    }
}
