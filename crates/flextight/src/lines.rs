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
    /// Bad CCD columns (window-relative pixel indices), repaired at take 1 only.
    bad_columns: [Vec<usize>; 3],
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
        }
    }

    pub fn set_bad_columns(&mut self, cols: [Vec<usize>; 3]) {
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
        for (c, cols) in self.bad_columns.iter().enumerate() {
            for &x in cols {
                if x > 0 && x + 1 < self.width {
                    out[x * 3 + c] = ((u32::from(out[(x - 1) * 3 + c])
                        + u32::from(out[(x + 1) * 3 + c]))
                        >> 1) as u16;
                }
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn decodes_le_msb_aligned() {
        let mut v = Vec::new();
        decode_samples(&[0xFC, 0xFF, 0x04, 0x00], &mut v);
        assert_eq!(v, vec![0x3FFF, 1]);
    }
}
