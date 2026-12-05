//! FlexColor's film repair (`CFilmRepair`, docs/re/image-pipeline.md §II.4): dust detection,
//! repair of the marked pixels and the grain median filter, on linear data before the classic
//! pipeline.
//!
//! FlexColor runs the stage on a 16-bit linear working buffer (`SetDataTable`: 14-bit data through
//! `(v/16383)^gamma * 65535`, gamma 2.0 for 3F files). Flexdrum already holds linear 14-bit data,
//! so the buffer is that scaled to 16 bits; pixels the stage leaves alone come back unchanged.
//!
//! Ported from the decompile (`re/decomp/CFilmRepairDust2.c`, `CFilmRepair.c`):
//! - Detection (`CFilmRepairDust2::FindDustAndScratch` 0x2c9c00): exact, including the pre-shift
//!   of the window sums, the rows and columns tested and the truncations.
//! - Growth (same function, after detection): a clean pixel next to dust is marked when it is
//!   darker than the mean of the clean pixels around it by more than `k` standard deviations
//!   (`CheckGoodPixels` 0x2c8fe0, red channel); then any clean pixel with three or four marked
//!   neighbors is marked. FlexColor keeps the window sums incrementally and they can drift when a
//!   pixel in the window is marked meanwhile; we sum each window afresh.
//! - Repair (`CFilmRepairDust2::Repair` 0x2cc228): a marked pixel with at least two clean
//!   4-neighbors gets the mean of the two brightest of them; the rest are filled along the
//!   shorter of the horizontal and vertical runs of marked pixels through them, interpolating
//!   between the clean ends and adding the grain of the column above the run's start
//!   (`GetRGBTexture` 0x2c6332); what is left is filled from repaired neighbors, up to four rounds.
//! - Grain filter (`CFilmRepair::GrainFilterAndLookup` 0x2c73f2, `Median3RGB` 0x2c7a1a).
//!
//! Not ported: the scratch tracer that FlexColor enables at 1575 dpi and up (`TraceScratch`,
//! `IsScratch`, `SetScratch`). FlexColor repairs in chunks of about `2r + 50` rows as lines
//! stream in; we repair the whole image at once and bound the vertical search to the same length.

use crate::image::Image;

/// Pixel states, FlexColor's `ePixStateType` values.
pub mod state {
    pub const CLEAN: u8 = 0;
    /// Scratch marks from Flexdrum's detector (FlexColor's scratch directions are 2 to 5).
    pub const SCRATCH: u8 = 2;
    /// Found by the detection test.
    pub const DUST: u8 = 8;
    /// Added by the growth passes.
    pub const GROWN: u8 = 9;
}

/// Which pixels the repair treats as damaged, one state per pixel (see [`state`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mask {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Mask {
    pub fn new(width: usize, height: usize) -> Mask {
        Mask {
            width,
            height,
            data: vec![state::CLEAN; width * height],
        }
    }

    pub fn get(&self, x: usize, y: usize) -> u8 {
        self.data[y * self.width + x]
    }

    pub fn marked(&self) -> usize {
        self.data.iter().filter(|&&s| s != state::CLEAN).count()
    }

    /// Rows `y0..y1`.
    pub fn rows(&self, y0: usize, y1: usize) -> Mask {
        Mask {
            width: self.width,
            height: y1 - y0,
            data: self.data[y0 * self.width..y1 * self.width].to_vec(),
        }
    }
}

/// Window radius of the detection test at a resolution: `round(dpi / 450)`.
pub fn radius(dpi: f64) -> usize {
    if dpi > 0.0 {
        (dpi / 450.0 + 0.5) as usize
    } else {
        0
    }
}

/// What the stage does to an image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// FlexColor's DustLevel over 100; above 0 finds dust, 0.5 is two standard deviations.
    pub level: f64,
    /// The image's resolution (the scan's dpi times the view's scale).
    pub dpi: f64,
    /// FlexColor's GrainReduction.
    pub grain: bool,
}

impl Params {
    /// Whether the stage changes anything.
    pub fn active(&self) -> bool {
        self.finds_dust() || self.grain
    }

    fn finds_dust(&self) -> bool {
        self.level > 0.0 && radius(self.dpi) > 0
    }

    /// Rows of context above and below a band that its result depends on (see [`apply`]).
    pub fn margin(&self) -> usize {
        let r = radius(self.dpi);
        let dust = if self.finds_dust() {
            // Detection window, two growth rings, the vertical run search, the grain sampled
            // above a run, and the four rounds of neighbor fills.
            r + 3 + run_limit(r) + 10 + 4
        } else {
            0
        };
        dust + usize::from(self.grain)
    }
}

/// Longest vertical run the repair interpolates across, FlexColor's chunk length (`GetLength`).
fn run_limit(r: usize) -> usize {
    2 * r + 50
}

/// Linear 14-bit to the 16-bit working scale, and back.
pub(crate) fn to_work(v: u16) -> u16 {
    ((u32::from(v.min(16383)) * 65535 + 8191) / 16383) as u16
}

fn from_work(v: u16) -> u16 {
    ((u32::from(v) * 16383 + 32767) / 65535) as u16
}

/// Runs the stage on linear 14-bit RGB: finds dust (or uses `mask` when given, e.g. from
/// Flexdrum's own detector), repairs it, then applies the grain filter. Returns the repaired
/// image and the mask used.
pub fn apply(linear: &Image, p: &Params, mask: Option<Mask>) -> (Image, Mask) {
    let (w, h) = (linear.width, linear.height);
    let mut buf: Vec<u16> = linear.data.iter().map(|&v| to_work(v)).collect();
    let mask = match mask {
        Some(m) => m,
        None if p.finds_dust() => find_dust(&buf, w, h, radius(p.dpi), p.level),
        None => Mask::new(w, h),
    };
    let mut changed = vec![false; w * h];
    if mask.marked() > 0 {
        repair(&mut buf, &mask, run_limit(radius(p.dpi)), &mut changed);
    }
    if p.grain {
        buf = grain_filter(&buf, w, h);
        changed.iter_mut().for_each(|c| *c = true);
    }
    let mut out = linear.clone();
    for (i, _) in changed.iter().enumerate().filter(|(_, c)| **c) {
        for c in 0..3 {
            out.data[i * 3 + c] = from_work(buf[i * 3 + c]);
        }
    }
    (out, mask)
}

/// Smallest `s` with `2^s >= n`: FlexColor shifts samples right by this before summing windows.
fn presum_shift(n: usize) -> u32 {
    let mut s = 0;
    while (1usize << s) < n {
        s += 1;
    }
    s
}

/// `FindDustAndScratch` without the scratch tracer, then the two growth passes. `buf` is 16-bit
/// linear RGB, `level` is DustLevel / 100.
pub fn find_dust(buf: &[u16], w: usize, h: usize, r: usize, level: f64) -> Mask {
    let mut mask = Mask::new(w, h);
    let n = 2 * r + 1;
    if r == 0 || w < n || h < n + 1 {
        return mask;
    }
    let nn = (n * n) as f64;
    let shift = presum_shift(n);
    let k = (1.0 - level) * 4.0;
    let kk = k * k / (nn - 1.0);
    let at = |x: usize, y: usize, c: usize| u32::from(buf[(y * w + x) * 3 + c] >> shift);

    // Column sums of the samples and their squares over the window's rows.
    let mut sum = vec![0u32; w * 3];
    let mut sq = vec![0u32; w * 3];
    for y in 0..n {
        for i in 0..w * 3 {
            let v = at(i / 3, y, i % 3);
            sum[i] += v;
            sq[i] += v * v;
        }
    }
    // FlexColor updates the column sums before testing, so its first tested row is r + 1.
    for y in r + 1..h - r {
        for i in 0..w * 3 {
            let (old, new) = (at(i / 3, y - r - 1, i % 3), at(i / 3, y + r, i % 3));
            sum[i] = sum[i] - old + new;
            sq[i] = sq[i] - old * old + new * new;
        }
        let mut s = [0f64; 3];
        let mut q = [0f64; 3];
        for x in 0..2 * r {
            for c in 0..3 {
                s[c] += f64::from(sum[x * 3 + c]);
                q[c] += f64::from(sq[x * 3 + c]);
            }
        }
        for x in r..w - r {
            for c in 0..3 {
                s[c] += f64::from(sum[(x + r) * 3 + c]);
                q[c] += f64::from(sq[(x + r) * 3 + c]);
            }
            let dust = (0..3).all(|c| {
                let v = f64::from(at(x, y, c));
                let mu = s[c] / nn;
                if mu <= v {
                    return false;
                }
                let d = (mu - v) as u32;
                let var = (q[c] - mu * mu * nn) * kk;
                f64::from((d * d) as i32) > var
            });
            if dust {
                mask.data[y * w + x] = state::DUST;
            }
            for c in 0..3 {
                s[c] -= f64::from(sum[(x - r) * 3 + c]);
                q[c] -= f64::from(sq[(x - r) * 3 + c]);
            }
        }
    }
    grow(buf, &mut mask, r, k);
    mask
}

/// The two growth passes after detection.
fn grow(buf: &[u16], mask: &mut Mask, r: usize, k: f64) {
    let (w, h) = (mask.width, mask.height);
    if w < 3 || h < 3 {
        return;
    }
    let red = |x: usize, y: usize| f64::from(buf[(y * w + x) * 3]);
    // A clean pixel beside dust is dust too if it is dark against the clean pixels around it.
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            if mask.data[i] >= 2 {
                continue;
            }
            let near = [i - w, i - 1, i + 1, i + w]
                .iter()
                .any(|&j| mask.data[j] == state::DUST);
            if !near {
                continue;
            }
            let (mut n, mut s, mut q) = (0usize, 0f64, 0f64);
            for yy in y.saturating_sub(r)..(y + r + 1).min(h) {
                for xx in x.saturating_sub(r)..(x + r + 1).min(w) {
                    if mask.data[yy * w + xx] == state::CLEAN {
                        let v = red(xx, yy);
                        n += 1;
                        s += v;
                        q += v * v;
                    }
                }
            }
            if n > 1 {
                let mean = s / n as f64;
                let v = red(x, y);
                let var = (q - n as f64 * mean * mean) / (n - 1) as f64;
                if v < mean && var * k * k < (mean - v) * (mean - v) {
                    mask.data[i] = state::GROWN;
                }
            }
        }
    }
    // Fill in: three or four marked 4-neighbors.
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            if mask.data[i] >= 2 {
                continue;
            }
            let dusty = |j: usize| matches!(mask.data[j], state::DUST | state::GROWN);
            let count = [i - w, i + w, i - 1, i + 1]
                .into_iter()
                .filter(|&j| dusty(j))
                .count();
            if count > 2 {
                mask.data[i] = state::GROWN;
            }
        }
    }
}

/// Up, down, left, right of `(x, y)` inside the image.
fn neighbors4(x: usize, y: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    [
        (y > 0).then(|| (y - 1) * w + x),
        (y + 1 < h).then(|| (y + 1) * w + x),
        (x > 0).then(|| y * w + x - 1),
        (x + 1 < w).then(|| y * w + x + 1),
    ]
    .into_iter()
    .flatten()
}

/// Mean of the two brightest (largest RGB sum) of the usable 4-neighbors, None with fewer than two.
fn two_brightest(
    buf: &[u16],
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    usable: impl Fn(usize) -> bool,
) -> Option<[u16; 3]> {
    // FlexColor keeps the two largest sums seen, earlier ones first on ties.
    let mut best: [Option<(u32, [u32; 3])>; 2] = [None, None];
    let mut found = 0;
    for j in neighbors4(x, y, w, h).filter(|&j| usable(j)) {
        let px = [0, 1, 2].map(|c| u32::from(buf[j * 3 + c]));
        let sum = px.iter().sum::<u32>();
        found += 1;
        match best {
            [Some((s0, _)), Some((s1, _))] if sum <= s0 && sum <= s1 => {}
            [Some((s0, _)), _] if sum <= s0 => best[1] = Some((sum, px)),
            _ => best = [Some((sum, px)), best[0]],
        }
    }
    match (found >= 2, best) {
        (true, [Some((_, a)), Some((_, b))]) => Some([0, 1, 2].map(|c| ((a[c] + b[c]) / 2) as u16)),
        _ => None,
    }
}

/// `CFilmRepairDust2::Repair` over the whole image. `changed` gets the pixels written.
fn repair(buf: &mut [u16], mask: &Mask, limit: usize, changed: &mut [bool]) {
    let (w, h) = (mask.width, mask.height);
    let m = &mask.data;
    let mut done = vec![false; w * h];
    let mut set = |buf: &mut [u16], i: usize, px: [u16; 3], done: &mut Vec<bool>| {
        buf[i * 3..i * 3 + 3].copy_from_slice(&px);
        done[i] = true;
        changed[i] = true;
    };

    // Pass 1: specks and the edges of larger marks, from their clean neighbors.
    let mut left = false;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            match m[i] {
                state::DUST | state::GROWN | 1 => {
                    match two_brightest(buf, x, y, w, h, |j| m[j] == state::CLEAN) {
                        Some(px) => set(buf, i, px, &mut done),
                        None => left = true,
                    }
                }
                state::CLEAN => {}
                _ => left = true,
            }
        }
    }

    // Pass 2: interpolate across the shorter run of marked pixels, adding grain.
    let mut stuck = false;
    if left {
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if m[i] == state::CLEAN || done[i] {
                    continue;
                }
                let clean = |xx: usize, yy: usize| m[yy * w + xx] == state::CLEAN;
                let horizontal = (0..x).rev().find(|&xx| clean(xx, y)).and_then(|xl| {
                    (x + 1..w)
                        .find(|&xx| clean(xx, y))
                        .map(|xr| (xl, xr, xr - xl - 1))
                });
                // FlexColor stops the downward search one row short of the end of its chunk.
                let vertical = (y.saturating_sub(limit)..y)
                    .rev()
                    .find(|&yy| clean(x, yy))
                    .and_then(|yu| {
                        (y + 1..(y + limit + 1).min(h - 1))
                            .find(|&yy| clean(x, yy))
                            .map(|yd| (yu, yd, yd - yu - 1))
                    });
                let ((xs, ys), (xe, ye)) = match (horizontal, vertical) {
                    (None, None) => {
                        stuck = true;
                        continue;
                    }
                    (Some((xl, xr, _)), None) => ((xl, y), (xr, y)),
                    (Some((xl, xr, hs)), Some((_, _, vs))) if hs <= vs => ((xl, y), (xr, y)),
                    (_, Some((yu, yd, _))) => ((x, yu), (x, yd)),
                };
                let rgb =
                    |xx: usize, yy: usize| [0, 1, 2].map(|c| f64::from(buf[(yy * w + xx) * 3 + c]));
                let (c0, c1) = (rgb(xs, ys), rgb(xe, ye));
                let len = if ys > 8 { 8 } else { ys.saturating_sub(1) };
                let texture = (len > 1).then(|| rgb_texture(buf, w, xs, ys, len));
                let (dx, dy) = (usize::from(xs < xe), usize::from(ys < ye));
                let (mut px, mut py) = (xs + dx, ys + dy);
                let mut step = 1;
                while (px, py) != (xe, ye) {
                    let j = py * w + px;
                    if !done[j] {
                        let t = if xs < xe {
                            (px - xs) as f64 / (xe - xs) as f64
                        } else {
                            (py - ys) as f64 / (ye - ys) as f64
                        };
                        let v = [0, 1, 2].map(|c| {
                            let g = texture.as_ref().map_or(0.0, |tx| tx[step % len][c]);
                            let v = c0[c] + (c1[c] - c0[c]) * t + g;
                            if v > 0.0 { v.min(65535.0) as u16 } else { 0 }
                        });
                        set(buf, j, v, &mut done);
                    }
                    step += 1;
                    px += dx;
                    py += dy;
                }
            }
        }
    }

    // Pass 3: what neither pass reached, from clean or repaired neighbors.
    for _ in 0..4 {
        if !stuck {
            break;
        }
        stuck = false;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if m[i] == state::CLEAN || done[i] {
                    continue;
                }
                let usable = |j: usize| m[j] == state::CLEAN || done[j];
                match two_brightest(buf, x, y, w, h, usable) {
                    Some(px) => set(buf, i, px, &mut done),
                    None => stuck = true,
                }
            }
        }
    }
}

/// `GetRGBTexture`: the grain of column `x` above row `y`, `len` rows up, each sample minus the
/// mean of it and its vertical neighbors (integer division, as FlexColor).
fn rgb_texture(buf: &[u16], w: usize, x: usize, y: usize, len: usize) -> Vec<[f64; 3]> {
    let at = |yy: usize, c: usize| i64::from(buf[(yy * w + x) * 3 + c]);
    (0..len)
        .map(|i| {
            let row = y - 1 - i;
            [0, 1, 2].map(|c| {
                let three = at(row - 1, c) + at(row, c) + at(row + 1, c);
                (at(row, c) - three / 3) as f64
            })
        })
        .collect()
}

/// `Median3RGB`: per channel the median of `a`, `b` (the center) and `d`, except that when two or
/// more channels have the center as their minimum, or two or more as their maximum, the center
/// is kept whole.
fn median3_rgb(a: [u16; 3], b: [u16; 3], d: [u16; 3]) -> [u16; 3] {
    let mut out = [0u16; 3];
    let (mut lows, mut highs) = (0, 0);
    for c in 0..3 {
        let (a, b, d) = (a[c], b[c], d[c]);
        out[c] = if a < b {
            if b < d {
                b
            } else {
                highs += 1;
                a.max(d)
            }
        } else if b <= d {
            lows += 1;
            a.min(d)
        } else {
            b
        };
    }
    if lows > 1 || highs > 1 { b } else { out }
}

/// `GrainFilterAndLookup`: a vertical median of three rows, then a horizontal median of three of
/// those, with the coherence rule of [`median3_rgb`]. The first and last row pass unchanged; the
/// first and last pixel of a row get the vertical median only.
fn grain_filter(buf: &[u16], w: usize, h: usize) -> Vec<u16> {
    let mut out = buf.to_vec();
    if h < 3 || w < 1 {
        return out;
    }
    let px = |x: usize, y: usize| -> [u16; 3] {
        let i = (y * w + x) * 3;
        [buf[i], buf[i + 1], buf[i + 2]]
    };
    let mut vert = vec![[0u16; 3]; w];
    for y in 1..h - 1 {
        for (x, v) in vert.iter_mut().enumerate() {
            *v = median3_rgb(px(x, y - 1), px(x, y), px(x, y + 1));
        }
        for x in 0..w {
            let v = if x == 0 || x + 1 == w {
                vert[x]
            } else {
                median3_rgb(vert[x - 1], vert[x], vert[x + 1])
            };
            let i = (y * w + x) * 3;
            out[i..i + 3].copy_from_slice(&v);
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Deterministic noise for synthetic scans.
    pub(crate) struct Rng(u64);

    impl Rng {
        pub(crate) fn new(seed: u64) -> Rng {
            Rng(seed.max(1))
        }

        pub(crate) fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }

        /// Roughly normal, mean 0, standard deviation 1.
        pub(crate) fn normal(&mut self) -> f64 {
            (0..12).map(|_| self.next()).sum::<f64>() - 6.0
        }
    }

    /// A smooth gradient with film-like grain, linear 14-bit.
    pub(crate) fn grainy(w: usize, h: usize, seed: u64) -> Image {
        let mut rng = Rng::new(seed);
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let base = 5000.0 + 4000.0 * x as f64 / w as f64 + 1500.0 * y as f64 / h as f64;
                // Each dye layer has grain of its own, partly shared (correlation 0.36).
                let shared = rng.normal() * 0.6;
                let i = (y * w + x) * 3;
                for (c, k) in [1.0, 0.8, 0.6].into_iter().enumerate() {
                    let g = (shared + rng.normal() * 0.8) * 60.0;
                    img.data[i + c] = ((base + g) * k).clamp(0.0, 16383.0) as u16;
                }
            }
        }
        img
    }

    /// Dark round specks: (center x, center y, radius) with the pixels they cover.
    pub(crate) fn add_specks(img: &mut Image, specks: &[(usize, usize, usize)]) -> Vec<usize> {
        let mut hit = Vec::new();
        for &(cx, cy, r) in specks {
            let r2 = (r * r) as isize + r as isize;
            for y in cy - r..=cy + r {
                for x in cx - r..=cx + r {
                    let (dx, dy) = (x as isize - cx as isize, y as isize - cy as isize);
                    if dx * dx + dy * dy <= r2 {
                        let i = y * img.width + x;
                        for c in 0..3 {
                            img.data[i * 3 + c] /= 6;
                        }
                        hit.push(i);
                    }
                }
            }
        }
        hit
    }

    pub(crate) fn speck_layout(w: usize, h: usize) -> Vec<(usize, usize, usize)> {
        let mut v = Vec::new();
        for (n, y) in (20..h - 20).step_by(37).enumerate() {
            for x in (20 + (n * 13) % 30..w - 20).step_by(41) {
                v.push((x, y, 1 + (x + y) % 3));
            }
        }
        v
    }

    #[test]
    fn radius_follows_resolution() {
        assert_eq!(radius(3200.0), 7);
        assert_eq!(radius(1575.0), 4);
        assert_eq!(radius(200.0), 0);
        assert_eq!(radius(0.0), 0);
        assert_eq!(presum_shift(15), 4);
        assert_eq!(presum_shift(9), 4);
        assert_eq!(presum_shift(3), 2);
    }

    #[test]
    fn working_scale_round_trips() {
        for v in 0..16384u16 {
            assert_eq!(from_work(to_work(v)), v);
        }
        assert_eq!(to_work(16383), 65535);
    }

    #[test]
    fn a_single_dark_pixel_is_found_and_repaired() {
        let mut img = grainy(64, 64, 7);
        let clean = img.clone();
        let i = 30 * 64 + 30;
        for c in 0..3 {
            img.data[i * 3 + c] /= 8;
        }
        let p = Params {
            level: 0.5,
            dpi: 1800.0,
            grain: false,
        };
        let (out, mask) = apply(&img, &p, None);
        assert_eq!(mask.get(30, 30), state::DUST);
        for c in 0..3 {
            let (got, want) = (out.data[i * 3 + c], clean.data[i * 3 + c]);
            assert!(got.abs_diff(want) < 400, "channel {c}: {got} vs {want}");
        }
        // Unmarked pixels come back bit for bit.
        for j in (0..64 * 64).filter(|&j| mask.data[j] == state::CLEAN) {
            assert_eq!(out.data[j * 3..j * 3 + 3], img.data[j * 3..j * 3 + 3]);
        }
    }

    #[test]
    fn dust_must_be_dark_in_every_channel() {
        let mut img = grainy(48, 48, 3);
        let i = 24 * 48 + 24;
        img.data[i * 3] /= 8; // red only
        let (_, mask) = apply(
            &img,
            &Params {
                level: 0.9,
                dpi: 1800.0,
                grain: false,
            },
            None,
        );
        assert_eq!(mask.get(24, 24), state::CLEAN);
    }

    #[test]
    fn level_zero_and_low_resolution_do_nothing() {
        let mut img = grainy(48, 48, 5);
        add_specks(&mut img, &[(24, 24, 2)]);
        for p in [
            Params {
                level: 0.0,
                dpi: 3200.0,
                grain: false,
            },
            Params {
                level: 0.5,
                dpi: 150.0,
                grain: false,
            },
        ] {
            assert!(!p.active());
            let (out, mask) = apply(&img, &p, None);
            assert_eq!(mask.marked(), 0);
            assert_eq!(out, img);
        }
    }

    #[test]
    fn larger_marks_are_filled_from_both_sides() {
        // A flat field with a 9 x 9 hole marked by hand: pass 2 interpolates, pass 1 the edges.
        let mut img = Image::new(40, 40);
        img.data.iter_mut().for_each(|v| *v = 8000);
        let mut mask = Mask::new(40, 40);
        for y in 15..24 {
            for x in 15..24 {
                let i = y * 40 + x;
                img.data[i * 3..i * 3 + 3].copy_from_slice(&[100, 100, 100]);
                mask.data[i] = state::DUST;
            }
        }
        let p = Params {
            level: 0.5,
            dpi: 1800.0,
            grain: false,
        };
        let (out, _) = apply(&img, &p, Some(mask));
        assert!(out.data.iter().all(|&v| v.abs_diff(8000) <= 1), "flat fill");
    }

    #[test]
    fn median_keeps_coherent_extremes_and_smooths_color_noise() {
        // Center darkest in all channels: kept whole (a real dark detail).
        assert_eq!(
            median3_rgb([10, 10, 10], [5, 5, 5], [12, 12, 12]),
            [5, 5, 5]
        );
        // Center an outlier in one channel only: that channel takes the median.
        assert_eq!(
            median3_rgb([10, 12, 10], [11, 30, 11], [12, 11, 12]),
            [11, 12, 11]
        );
        // Ties count as an extreme: two channels at their minimum keep the center.
        assert_eq!(
            median3_rgb([10, 10, 10], [10, 30, 10], [11, 11, 11]),
            [10, 30, 10]
        );
    }

    #[test]
    fn grain_filter_leaves_flat_areas_and_edges_alone() {
        let mut img = Image::new(8, 6);
        for (i, v) in img.data.iter_mut().enumerate() {
            *v = if (i / 3) % 8 < 4 { 3000 } else { 9000 };
        }
        let (out, _) = apply(
            &img,
            &Params {
                level: 0.0,
                dpi: 0.0,
                grain: true,
            },
            None,
        );
        assert_eq!(out, img);
    }

    /// Detection and repair quality on a grainy gradient with specks of radius 1 to 3 px, at
    /// 1800 and 3200 dpi (r = 4 and 7). FlexColor's test includes the speck in the window's
    /// statistics, so specks large against the window hide themselves; prints the numbers per
    /// size and asserts generous floors.
    #[test]
    fn synthetic_specks_are_found_and_repaired() {
        let (w, h) = (400, 300);
        let clean = grainy(w, h, 11);
        let mut img = clean.clone();
        let specks = speck_layout(w, h);
        let hit = add_specks(&mut img, &specks);
        let in_speck: std::collections::HashSet<usize> = hit.iter().copied().collect();
        for dpi in [1800.0, 3200.0] {
            let p = Params {
                level: 0.5,
                dpi,
                grain: false,
            };
            let (out, mask) = apply(&img, &p, None);
            let recall = |size: usize| {
                let of: Vec<_> = specks.iter().filter(|s| s.2 == size).collect();
                of.iter()
                    .filter(|&&&(cx, cy, _)| mask.get(cx, cy) != state::CLEAN)
                    .count() as f64
                    / of.len() as f64
            };
            // A marked pixel counts as right when it is in a speck or touches one.
            let near = |i: usize| {
                let (x, y) = (i % w, i / w);
                (y.saturating_sub(1)..(y + 2).min(h)).any(|yy| {
                    (x.saturating_sub(1)..(x + 2).min(w))
                        .any(|xx| in_speck.contains(&(yy * w + xx)))
                })
            };
            let marked: Vec<usize> = (0..w * h)
                .filter(|&i| mask.data[i] != state::CLEAN)
                .collect();
            let precision =
                marked.iter().filter(|&&i| near(i)).count() as f64 / marked.len().max(1) as f64;
            let err = |a: &Image, px: &[usize]| {
                px.iter()
                    .map(|&i| {
                        (0..3)
                            .map(|c| f64::from(a.data[i * 3 + c].abs_diff(clean.data[i * 3 + c])))
                            .sum::<f64>()
                            / 3.0
                    })
                    .sum::<f64>()
                    / px.len().max(1) as f64
            };
            let small: Vec<usize> = specks
                .iter()
                .filter(|s| s.2 == 1)
                .flat_map(|&(cx, cy, _)| [cy * w + cx - 1, cy * w + cx, cy * w + cx + 1])
                .collect();
            println!(
                "classic {dpi} dpi: recall r1 {:.2} r2 {:.2} r3 {:.2}, {} marked px, precision {:.3}, speck error {:.0} -> {:.0} (r1 specks {:.0} -> {:.0})",
                recall(1),
                recall(2),
                recall(3),
                marked.len(),
                precision,
                err(&img, &hit),
                err(&out, &hit),
                err(&img, &small),
                err(&out, &small),
            );
            assert!(recall(1) > 0.9, "{dpi}: recall {}", recall(1));
            assert!(precision > 0.5, "{dpi}: precision {precision}");
            assert!(err(&out, &small) < err(&img, &small) * 0.2);
        }
    }
}
