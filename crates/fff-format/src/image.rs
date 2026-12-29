//! Interleaved RGB images on the 0..16383 scale.

/// Fewest source pixels worth processing on more than one thread.
const MIN_PARALLEL_PIXELS: usize = 1 << 18;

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

    /// The image as bytes (width and height as u32, then the samples, all little-endian), for a
    /// disk cache.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + self.data.len() * 2);
        out.extend((self.width as u32).to_le_bytes());
        out.extend((self.height as u32).to_le_bytes());
        out.extend(self.data.iter().flat_map(|s| s.to_le_bytes()));
        out
    }

    /// An image from exactly the bytes of [`Image::to_bytes`]; None for anything else.
    pub fn from_bytes(b: &[u8]) -> Option<Image> {
        let (dims, px) = b.split_at_checked(8)?;
        let dim = |i: usize| u32::from_le_bytes(dims[i..i + 4].try_into().unwrap()) as usize;
        let (width, height) = (dim(0), dim(4));
        if px.len() != width.checked_mul(height)?.checked_mul(6)? {
            return None;
        }
        let data = px
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        Some(Image {
            width,
            height,
            data,
        })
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

    /// The pixels inside `(x, y, width, height)`, which must lie within the image.
    pub fn cut(&self, (x, y, width, height): (usize, usize, usize, usize)) -> Image {
        let mut data = Vec::with_capacity(width * height * 3);
        for row in y..y + height {
            data.extend_from_slice(&self.row(row)[x * 3..(x + width) * 3]);
        }
        Image {
            width,
            height,
            data,
        }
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
        let span = |o: usize, src: usize, dst: usize| {
            let a = o * src / dst;
            (a, ((o + 1) * src / dst).max(a + 1))
        };
        let xs: Vec<(usize, usize)> = (0..w).map(|ox| span(ox, self.width, w)).collect();
        let line = w * 3;
        let mut out = Image::new(w, h);
        // Bands of output rows, each summing its source rows as slices.
        let band = |oy0: usize, band: &mut [u16]| {
            let mut acc = vec![0u64; line];
            for (oy, dst) in (oy0..).zip(band.chunks_exact_mut(line)) {
                let (y0, y1) = span(oy, self.height, h);
                acc.fill(0);
                for y in y0..y1 {
                    let row = self.row(y);
                    for (a, &(x0, x1)) in acc.as_chunks_mut::<3>().0.iter_mut().zip(&xs) {
                        for p in row[x0 * 3..x1 * 3].as_chunks::<3>().0 {
                            a[0] += u64::from(p[0]);
                            a[1] += u64::from(p[1]);
                            a[2] += u64::from(p[2]);
                        }
                    }
                }
                let ny = (y1 - y0) as u64;
                for ((d, a), &(x0, x1)) in dst
                    .as_chunks_mut::<3>()
                    .0
                    .iter_mut()
                    .zip(acc.as_chunks::<3>().0)
                    .zip(&xs)
                {
                    let n = ny * (x1 - x0) as u64;
                    *d = [(a[0] / n) as u16, (a[1] / n) as u16, (a[2] / n) as u16];
                }
            }
        };
        let parts = if self.width * self.height < MIN_PARALLEL_PIXELS {
            1
        } else {
            flexdrum_pool::threads()
        };
        let rows = h.div_ceil(parts);
        flexdrum_pool::map(out.data.chunks_mut(rows * line).enumerate(), |(i, part)| {
            band(i * rows, part)
        });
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
                for px in self.data.as_chunks::<3>().0.iter().rev() {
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
                if out.data.is_empty() {
                    return out;
                }
                // Each worker owns output rows (source columns). Read a short strip
                // of source rows at a time so adjacent columns reuse cache lines
                // and each write covers a contiguous run of output pixels.
                const STRIP_ROWS: usize = 16;
                let parts = if w * h < MIN_PARALLEL_PIXELS {
                    1
                } else {
                    flexdrum_pool::threads()
                };
                let rows = h.div_ceil(parts);
                let src = self.data.as_chunks::<3>().0;
                let dst = out.data.as_chunks_mut::<3>().0;
                flexdrum_pool::map(dst.chunks_mut(rows * w).enumerate(), |(i, band)| {
                    for (j, strip) in src.chunks(STRIP_ROWS * h).enumerate() {
                        let first = j * STRIP_ROWS;
                        let n = strip.len() / h;
                        for (x, line) in (i * rows..).zip(band.chunks_exact_mut(w)) {
                            let source_rows = strip.chunks_exact(h);
                            if q == 1 {
                                for (px, row) in line[w - first - n..w - first]
                                    .iter_mut()
                                    .zip(source_rows.rev())
                                {
                                    *px = row[x];
                                }
                            } else {
                                for (px, row) in line[first..first + n].iter_mut().zip(source_rows)
                                {
                                    *px = row[h - 1 - x];
                                }
                            }
                        }
                    }
                });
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
    fn bytes_read_back_exactly() {
        let mut img = sample();
        img.data[4] = 16383;
        let b = img.to_bytes();
        assert_eq!(Image::from_bytes(&b), Some(img));
        assert_eq!(Image::from_bytes(&b[..b.len() - 1]), None);
        assert_eq!(Image::from_bytes(&[b.as_slice(), &[0]].concat()), None);
        assert_eq!(Image::from_bytes(&[0; 4]), None);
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
    fn quarter_turns_match_coordinates() {
        for (w, h) in [(0, 5), (5, 0), (1, 7), (9, 1), (67, 35), (641, 481)] {
            let img = noise(w, h);
            for q in [1, 3] {
                let out = img.rotate(q);
                assert_eq!((out.width, out.height), (h, w));
                for y in 0..h {
                    for x in 0..w {
                        let (u, v) = if q == 1 {
                            (h - 1 - y, x)
                        } else {
                            (y, w - 1 - x)
                        };
                        assert_eq!(out.pixel(u, v), img.pixel(x, y));
                    }
                }
            }
        }
    }

    /// cargo test --release -p fff-format rotate_time -- --ignored --nocapture
    #[test]
    #[ignore = "timing only"]
    fn rotate_time() {
        let img = noise(6000, 4000);
        for q in [1, 3] {
            std::hint::black_box(img.rotate(q));
            let mut times = [0.0; 7];
            for ms in &mut times {
                let start = std::time::Instant::now();
                let out = img.rotate(q);
                *ms = start.elapsed().as_secs_f64() * 1000.0;
                std::hint::black_box(out);
            }
            times.sort_by(f64::total_cmp);
            eprintln!("{}° 24 MP median {:.2} ms", q * 90, times[3]);
        }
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

    /// The pixel-by-pixel downscale `downscale_to` replaced, kept as the reference.
    fn downscale_reference(img: &Image, w: usize, h: usize) -> Image {
        let (w, h) = (w.clamp(1, img.width.max(1)), h.clamp(1, img.height.max(1)));
        let mut out = Image::new(w, h);
        for oy in 0..h {
            let (y0, y1) = (
                oy * img.height / h,
                ((oy + 1) * img.height / h).max(oy * img.height / h + 1),
            );
            for ox in 0..w {
                let (x0, x1) = (
                    ox * img.width / w,
                    ((ox + 1) * img.width / w).max(ox * img.width / w + 1),
                );
                let mut acc = [0u64; 3];
                for y in y0..y1 {
                    for x in x0..x1 {
                        let p = img.pixel(x, y);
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

    fn noise(w: usize, h: usize) -> Image {
        let mut s = 0x2545_f491_4f6c_dd1du64;
        let mut img = Image::new(w, h);
        for v in &mut img.data {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            *v = (s % 16384) as u16;
        }
        img
    }

    #[test]
    fn downscale_matches_the_reference() {
        // Small images (one thread) and one past the threading threshold, odd ratios included.
        for (sw, sh) in [(1, 1), (7, 5), (37, 23), (101, 3), (640, 480)] {
            let img = noise(sw, sh);
            for (w, h) in [
                (1, 1),
                (sw, sh),
                (sw / 2, sh / 3),
                (sw * 2 / 3, sh - 1),
                (3, sh),
            ] {
                assert_eq!(
                    img.downscale_to(w, h),
                    downscale_reference(&img, w, h),
                    "{sw}x{sh} to {w}x{h}"
                );
            }
        }
    }

    /// Run with `cargo test --release -p fff-format downscale_time -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn downscale_time() {
        let img = noise(10_000, 8_000);
        let time = |label: &str, f: &dyn Fn() -> Image| {
            let t = std::time::Instant::now();
            let out = f();
            eprintln!("{label}: {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
            out
        };
        for _ in 0..2 {
            let old = time("reference", &|| downscale_reference(&img, 2400, 1920));
            let new = time("downscale_to", &|| img.downscale_to(2400, 1920));
            assert_eq!(old, new);
        }
    }
}
