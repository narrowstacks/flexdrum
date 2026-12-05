//! Interleaved RGB images on the 0..16383 scale.

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    /// RGB interleaved, row-major.
    pub data: Vec<u16>,
}

impl Image {
    pub fn new(width: usize, height: usize) -> Image {
        Image {
            width,
            height,
            data: vec![0; width * height * 3],
        }
    }

    /// Wraps interleaved RGB samples, `width` pixels per row.
    pub fn from_interleaved(width: usize, data: Vec<u16>) -> Image {
        assert!(
            width > 0 && data.len().is_multiple_of(width * 3),
            "ragged image data"
        );
        Image {
            width,
            height: data.len() / (width * 3),
            data,
        }
    }

    pub fn row(&self, y: usize) -> &[u16] {
        &self.data[y * self.width * 3..(y + 1) * self.width * 3]
    }

    pub fn row_mut(&mut self, y: usize) -> &mut [u16] {
        let w = self.width * 3;
        &mut self.data[y * w..(y + 1) * w]
    }

    pub fn pixel(&self, x: usize, y: usize) -> [u16; 3] {
        let i = (y * self.width + x) * 3;
        [self.data[i], self.data[i + 1], self.data[i + 2]]
    }

    /// Box-filtered downscale so the long side is at most `max_side` (no upscaling).
    pub fn downscale(&self, max_side: usize) -> Image {
        let long = self.width.max(self.height).max(1);
        if long <= max_side {
            return self.clone();
        }
        self.downscale_to(
            (self.width * max_side / long).max(1),
            (self.height * max_side / long).max(1),
        )
    }

    /// Box-filtered downscale to exactly `w` x `h` (each at most the current size, at least 1).
    pub fn downscale_to(&self, w: usize, h: usize) -> Image {
        let (w, h) = (
            w.clamp(1, self.width.max(1)),
            h.clamp(1, self.height.max(1)),
        );
        let mut out = Image::new(w, h);
        for oy in 0..h {
            let (y0, y1) = (
                oy * self.height / h,
                ((oy + 1) * self.height / h).max(oy * self.height / h + 1),
            );
            for ox in 0..w {
                let (x0, x1) = (
                    ox * self.width / w,
                    ((ox + 1) * self.width / w).max(ox * self.width / w + 1),
                );
                let mut acc = [0u64; 3];
                for y in y0..y1 {
                    for x in x0..x1 {
                        let p = self.pixel(x, y);
                        for c in 0..3 {
                            acc[c] += u64::from(p[c]);
                        }
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u64;
                let i = (oy * w + ox) * 3;
                for c in 0..3 {
                    out.data[i + c] = (acc[c] / n) as u16;
                }
            }
        }
        out
    }

    pub fn mirror(&self) -> Image {
        let mut out = self.clone();
        for y in 0..self.height {
            let src = self.row(y);
            let dst = out.row_mut(y);
            for x in 0..self.width {
                let s = (self.width - 1 - x) * 3;
                dst[x * 3..x * 3 + 3].copy_from_slice(&src[s..s + 3]);
            }
        }
        out
    }

    /// Rotates clockwise by `quarter_turns` * 90 degrees.
    pub fn rotate(&self, quarter_turns: u32) -> Image {
        match quarter_turns % 4 {
            0 => self.clone(),
            2 => {
                let mut data = Vec::with_capacity(self.data.len());
                for px in self.data.chunks_exact(3).rev() {
                    data.extend_from_slice(px);
                }
                Image {
                    width: self.width,
                    height: self.height,
                    data,
                }
            }
            q => {
                let (w, h) = (self.height, self.width);
                let mut out = Image::new(w, h);
                for y in 0..self.height {
                    for x in 0..self.width {
                        let (nx, ny) = if q == 1 {
                            (self.height - 1 - y, x)
                        } else {
                            (y, self.width - 1 - x)
                        };
                        let i = (ny * w + nx) * 3;
                        out.data[i..i + 3].copy_from_slice(&self.pixel(x, y));
                    }
                }
                out
            }
        }
    }
}

/// FlexColor's scanner gamma (`AddGamma` 0x394eec): linear 14-bit to gamma-2.0 14-bit.
pub fn gamma2_lut() -> Vec<u16> {
    (0..16384)
        .map(|i| ((i as f64 / 16383.0).sqrt() * 16383.0).min(16383.0) as u16)
        .collect()
}

/// Inverse of `gamma2_lut` for data read from FlexColor's 3F files.
pub fn gamma2_to_linear(v: u16) -> u16 {
    let v = f64::from(v.min(16383));
    (v * v / 16383.0).round() as u16
}

/// 14-bit to full-range 16-bit, as FlexColor expands previews (`v*4 + v>>12`).
pub fn to16(v: u16) -> u16 {
    (v << 2) | (v >> 12)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Image {
        Image {
            width: 3,
            height: 2,
            data: (0..18).collect(),
        }
    }

    #[test]
    fn rotations_compose() {
        let img = sample();
        assert_eq!(img.rotate(1).rotate(3), img);
        assert_eq!(img.rotate(1).rotate(1), img.rotate(2));
        assert_eq!(img.rotate(1).pixel(1, 0), img.pixel(0, 0));
        assert_eq!(img.mirror().mirror(), img);
    }

    #[test]
    fn downscale_averages() {
        let img = Image {
            width: 2,
            height: 2,
            data: vec![0, 0, 0, 100, 100, 100, 200, 200, 200, 300, 300, 300],
        };
        assert_eq!(img.downscale(1).data, vec![150, 150, 150]);
    }
}
