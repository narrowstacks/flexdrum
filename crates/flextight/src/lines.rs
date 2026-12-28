//! Turns raw scanner lines into corrected RGB lines (`NextLine` 0x3aa25c, docs/re/scan-flow.md §4).

use crate::calibration::Gains;

/// Converts the scanner's little-endian, MSB-aligned 16-bit samples to 14-bit values
/// (`SwapBuffer`: confirmed little-endian from the PPC build).
pub fn decode_samples(bytes: &[u8], out: &mut Vec<u16>) {
    out.clear();
    out.extend(
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes([b[0], b[1]]) >> 2),
    );
}

/// Reassembles RGB from the trilinear CCD and applies dark/white correction.
///
/// Output line k takes R from raw line k+2g, G from k+g and B from k. Feed raw lines with
/// [`LineAssembler::push`]; once 2g+1 lines are in, every push yields one output line.
pub struct LineAssembler {
    gap: usize,
    ring: Vec<Vec<u16>>,
    pushed: usize,
    /// Samples to skip at the start of each raw line (24/take dark pixels x 3).
    special_samples: usize,
    /// Offset of this window inside the full-CCD calibration arrays, in samples.
    cal_offset: usize,
    width: usize,
    gains: Gains,
    /// Bad CCD columns per channel (window columns, sorted), repaired at every take.
    bad_columns: [Vec<usize>; 3],
    /// What the calibrated dark level is multiplied with now ([`LineAssembler::set_dark_factor`]).
    dark_factor: f32,
}

impl LineAssembler {
    /// `x0` is the window's first pixel in take-binned CCD pixels; `special` the dark pixels per line.
    pub fn new(gap: u32, width: u32, x0: u32, special: u32, gains: Gains) -> LineAssembler {
        let n = 2 * gap as usize + 1;
        LineAssembler {
            gap: gap as usize,
            ring: vec![Vec::new(); n],
            pushed: 0,
            special_samples: special as usize * 3,
            cal_offset: (x0 + special) as usize * 3,
            width: width as usize,
            gains,
            bad_columns: Default::default(),
            dark_factor: 1.0,
        }
    }

    /// The dark level of the lines pushed from now on, as a multiple of the calibrated one: it
    /// moves with the sensor's temperature (`TempCompDarkFactor`, FlexColor 4.0.3 70283360).
    pub fn set_dark_factor(&mut self, factor: f32) {
        self.dark_factor = factor;
    }

    /// Window columns to repair per channel, as [`window_bad_columns`] gives them.
    pub fn set_bad_columns(&mut self, mut cols: [Vec<usize>; 3]) {
        for c in &mut cols {
            c.sort_unstable();
            c.dedup();
        }
        self.bad_columns = cols;
    }

    /// Lines that must be read before the first output line appears.
    pub fn priming_lines(&self) -> usize {
        self.ring.len() - 1
    }

    /// Dark-subtracts a raw line (`AdjustDarkOffset`) and stores it. Returns an output line when ready.
    pub fn push(&mut self, raw: &[u16]) -> Option<Vec<u16>> {
        let n = self.ring.len();
        let slot = self.pushed % n;
        let mut line = raw.to_vec();
        for (j, v) in line.iter_mut().enumerate().skip(self.special_samples) {
            let d = self
                .gains
                .dark
                .get(self.cal_offset - self.special_samples + j)
                .copied()
                .unwrap_or(0);
            let d = if self.dark_factor == 1.0 {
                d
            } else {
                (d as f32 * self.dark_factor).round() as i32
            };
            *v = (i32::from(*v) - d).max(0) as u16;
        }
        self.ring[slot] = line;
        self.pushed += 1;
        if self.pushed < n {
            return None;
        }
        let k = self.pushed - n; // index of the output line
        let r = &self.ring[(k + 2 * self.gap) % n];
        let g = &self.ring[(k + self.gap) % n];
        let b = &self.ring[k % n];
        let mut out = vec![0u16; self.width * 3];
        for x in 0..self.width {
            let j = self.special_samples + x * 3;
            for (c, src) in [r, g, b].into_iter().enumerate() {
                let raw = i64::from(src.get(j + c).copied().unwrap_or(0));
                let gain = i64::from(
                    self.gains
                        .gain
                        .get(self.cal_offset + x * 3 + c)
                        .copied()
                        .unwrap_or(10000),
                );
                let v = raw * gain / 10000 + i64::from(self.gains.pedestal);
                out[x * 3 + c] = v.clamp(0, 0x3FFF) as u16;
            }
        }
        repair_columns(&mut out, self.width, &self.bad_columns);
        Some(out)
    }
}

/// Turns an RGB line around, for a sensor that sees the film from the other side.
pub fn mirror_pixels(line: &mut [u16]) {
    line.as_chunks_mut::<3>().0.reverse();
}

/// Averages `factor` input lines into each output line, weighing a line that spans two outputs by
/// its share of each: the way back from a scan with a [`crate::traits::ScanTraits::line_factor`].
/// FlexColor resizes here too (`CResize`), with a filter that was not decoded.
pub struct LineResizer {
    factor: f64,
    /// Input lines taken, and output lines given.
    taken: u32,
    given: u32,
    sum: Vec<f64>,
}

impl LineResizer {
    /// None for a factor of 1: the lines pass through as they are.
    pub fn new(factor: f64) -> Option<LineResizer> {
        (factor > 1.0).then(|| LineResizer {
            factor,
            taken: 0,
            given: 0,
            sum: Vec::new(),
        })
    }

    /// Takes a line; returns an output line when it completes one.
    pub fn push(&mut self, line: &[u16]) -> Option<Vec<u16>> {
        self.sum.resize(line.len(), 0.0);
        let start = f64::from(self.taken);
        let end = f64::from(self.given + 1) * self.factor;
        self.taken += 1;
        // The part of this line inside the current output line. The slack is for 5/3, where
        // three outputs end on a whole line.
        let inside = (end - start).min(1.0);
        for (s, &v) in self.sum.iter_mut().zip(line) {
            *s += inside * f64::from(v);
        }
        if start + 1.0 < end - 1e-6 {
            return None;
        }
        self.given += 1;
        let out = self
            .sum
            .iter()
            .map(|s| (s / self.factor).round() as u16)
            .collect();
        for (s, &v) in self.sum.iter_mut().zip(line) {
            *s = (1.0 - inside) * f64::from(v);
        }
        Some(out)
    }
}

/// Window columns that hold a defective CCD pixel, per channel, for a window of `width` columns
/// starting at take-binned pixel `x0`.
///
/// `ccd` are the CCD page's columns ([`crate::pages::CcdPage::bad_columns`]): indices into a
/// full take-1 line that count its dark reference pixels, since FlexColor's repair
/// (`RemoveCCDImprint`, FlexColor.dll 4.8.9.1 0x703518e0) subtracts both the window x
/// (`this+0x40`) and the line's dark pixels (`this+0x47c`). At take `t` a window column bins
/// `t` CCD pixels, so a defect marks the column that holds it. FlexColor repairs at take 1
/// only, where a defect is a whole column; binned, it still shows as a fainter line.
pub fn window_bad_columns(ccd: &[Vec<u16>; 3], take: u8, x0: u32, width: u32) -> [Vec<usize>; 3] {
    let dark = crate::model::f848::special_pixels(1);
    let take = u32::from(take.max(1));
    ccd.each_ref().map(|cols| {
        let mut out: Vec<usize> = cols
            .iter()
            .filter_map(|&col| u32::from(col).checked_sub(dark))
            .filter_map(|px| (px / take).checked_sub(x0))
            .filter(|&x| x < width)
            .map(|x| x as usize)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    })
}

/// Replaces each bad column of an RGB line with a straight line between the nearest good
/// columns on either side, per channel. For a lone column that is FlexColor's average of its
/// two neighbours; runs of adjacent bad columns are bridged instead of averaged with each other.
/// The first and last columns have no neighbour on one side and are left alone, as FlexColor.
/// `bad` must be sorted.
fn repair_columns(out: &mut [u16], width: usize, bad: &[Vec<usize>; 3]) {
    for (c, cols) in bad.iter().enumerate() {
        let good = |x: &usize| cols.binary_search(x).is_err();
        for &x in cols {
            let left = (0..x).rev().find(good);
            let right = (x + 1..width).find(good);
            if let (Some(l), Some(r)) = (left, right) {
                let (a, b) = (i64::from(out[l * 3 + c]), i64::from(out[r * 3 + c]));
                let v = a + (b - a) * (x - l) as i64 / (r - l) as i64;
                out[x * 3 + c] = v as u16;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resizer_averages_its_factor_of_lines() {
        assert!(LineResizer::new(1.0).is_none());
        let run = |factor, input: &[u16]| {
            let mut r = LineResizer::new(factor).unwrap();
            input
                .iter()
                .filter_map(|&v| r.push(&[v]).map(|l| l[0]))
                .collect::<Vec<_>>()
        };
        assert_eq!(run(2.0, &[10, 20, 30, 50, 7]), [15, 40]);
        // 5/3: line 1 is split 2:1 and line 3 1:2, so three outputs take five lines.
        assert_eq!(run(5.0 / 3.0, &[100, 100, 100, 100, 100, 100]), [100; 3]);
        assert_eq!(run(5.0 / 3.0, &[0, 30, 60, 90, 120]), [12, 60, 108]);
    }

    #[test]
    fn a_mirrored_line_is_turned_around_pixel_by_pixel() {
        let mut line = [1, 2, 3, 4, 5, 6];
        mirror_pixels(&mut line);
        assert_eq!(line, [4, 5, 6, 1, 2, 3]);
    }

    #[test]
    fn realigns_trilinear_rows() {
        // gap 1, 1 pixel, no special pixels. Raw line i holds (R=i, G=10+i, B=20+i).
        let mut a = LineAssembler::new(1, 1, 0, 0, Gains::unity(3));
        let mut outs = Vec::new();
        for i in 0..5u16 {
            if let Some(o) = a.push(&[i, 10 + i, 20 + i]) {
                outs.push(o);
            }
        }
        // Output 0: R from raw 2, G from raw 1, B from raw 0.
        assert_eq!(outs[0], vec![2, 11, 20]);
        assert_eq!(outs.len(), 3);
    }

    #[test]
    fn maps_ccd_columns_to_window_columns() {
        // Column 1521 counts the 24 dark pixels: CCD pixel 1497.
        let ccd = [vec![1521, 20, 9000], vec![1521, 1522], vec![]];
        // Take 1, window from pixel 1000: column 497. 20 is a dark pixel, 9000 off the CCD.
        assert_eq!(
            window_bad_columns(&ccd, 1, 1000, 2000),
            [vec![497], vec![497, 498], vec![]]
        );
        // Take 4: pixel 1497 is in binned pixel 374, pixels 1497 and 1498 share it.
        assert_eq!(
            window_bad_columns(&ccd, 4, 300, 500),
            [vec![74], vec![74], vec![]]
        );
        // Left of the window, or past its right edge.
        assert_eq!(
            window_bad_columns(&ccd, 1, 1500, 100)[0],
            Vec::<usize>::new()
        );
        assert_eq!(window_bad_columns(&ccd, 1, 0, 1497)[0], Vec::<usize>::new());
        assert_eq!(window_bad_columns(&ccd, 1, 0, 1498)[0], vec![1497]);
    }

    #[test]
    fn repairs_bad_columns_from_good_neighbours() {
        // 7 columns, flat 100 in G and B; R is a ramp with a stuck column 2 and a run 4..5.
        let mut a = LineAssembler::new(0, 7, 0, 0, Gains::unity(21));
        a.set_bad_columns([vec![5, 2, 4], vec![0, 3, 6], vec![]]);
        let raw: Vec<u16> = (0..7u16)
            .flat_map(|x| {
                let r = if [2, 4, 5].contains(&x) {
                    9000
                } else {
                    x * 100
                };
                [r, if x == 3 { 0 } else { 100 }, 100]
            })
            .collect();
        let out = a.push(&raw).unwrap();
        let red: Vec<u16> = out.iter().step_by(3).copied().collect();
        // Column 2 is the mean of 1 and 3; 4 and 5 are bridged from 3 to 6.
        assert_eq!(red, vec![0, 100, 200, 300, 400, 500, 600]);
        let green: Vec<u16> = out.iter().skip(1).step_by(3).copied().collect();
        // The edge columns 0 and 6 stay, as FlexColor; 3 is repaired.
        assert_eq!(green, vec![100; 7]);
    }

    #[test]
    fn decodes_le_msb_aligned() {
        let mut v = Vec::new();
        decode_samples(&[0xFC, 0xFF, 0x04, 0x00], &mut v);
        assert_eq!(v, vec![0x3FFF, 1]);
    }
}
