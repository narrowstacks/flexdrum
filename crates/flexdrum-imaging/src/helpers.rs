//! The shared numeric helpers of the imaging crate: order statistics (percentile, median),
//! luma and gray, 14-bit to 8-bit conversion, the Gaussian blurs (box-approximated, and exact
//! taps for banded renders), and [`Pages`], the working buffer for large planes. Look here
//! before writing one of these in a module of its own.
//!
//! Where two variants differ on purpose, both live here under names that say which is which.
//! Every order statistic returns `None` for an empty input; the caller decides what that means.
//!
//! Deliberately not here: the classic sharpener's integer kernel steps (`sharpen.rs`, FlexColor's
//! own arithmetic with wrapping 16-bit sums), `ColorMap`'s equal-weight luma in `color.rs`
//! (FlexColor's `333 * (R + G + B) / 1000`), and the DNG preview's sRGB encoding in `dng.rs`
//! (floating-point camera values, not 14-bit samples).

use serde::{Deserialize, Serialize};

use crate::pipeline::{band_rows, fill_rows, par_rows};

// Order statistics.

/// The `q` quantile (0..1) of `v`: the element at rank `round((len - 1) * q)` in ascending
/// `total_cmp` order, found by selection (reorders `v`).
pub fn percentile(v: &mut [f32], q: f32) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    let i = (((v.len() - 1) as f32 * q).round() as usize).min(v.len() - 1);
    Some(*v.select_nth_unstable_by(i, f32::total_cmp).1)
}

/// [`percentile`] of an already sorted slice with `pct` in percent (0..100), for several
/// quantiles of one sort. The rank is `round((len - 1) * pct / 100)`, multiplied before it is
/// divided: the negative fit's clip points depend on that order of operations, so this does not
/// go through [`percentile`].
pub fn percentile_sorted_pct(sorted: &[f32], pct: f32) -> Option<f32> {
    if sorted.is_empty() {
        return None;
    }
    Some(sorted[percentile_rank_pct(sorted.len(), pct)])
}

/// Zero-based rank for a nonempty sample, with the rounding of [`percentile_sorted_pct`].
pub(crate) fn percentile_rank_pct(len: usize, pct: f32) -> usize {
    let i = ((len - 1) as f32 * pct / 100.0).round() as usize;
    i.min(len - 1)
}

/// The median of `v`, the mean of the two middle elements when `len` is even (reorders `v`).
pub fn median(v: &mut [f32]) -> Option<f32> {
    let m = v.len() / 2;
    let hi = median_high(v)?;
    if v.len().is_multiple_of(2) {
        // After the selection the lower half holds the `m` smallest; its largest is rank `m - 1`.
        let lo = v[..m].iter().copied().max_by(f32::total_cmp)?;
        Some((lo + hi) / 2.0)
    } else {
        Some(hi)
    }
}

/// The high median of `v`: the element at rank `len / 2` (the upper of the two middle ones when
/// `len` is even), found by selection (reorders `v`). Always one of the inputs.
pub fn median_high(v: &mut [f32]) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    let m = v.len() / 2;
    Some(*v.select_nth_unstable_by(m, f32::total_cmp).1)
}

/// The high median of `v` and its robust standard deviation, 1.4826 times the median absolute
/// deviation (at least 1e-4). Reorders `v`.
pub fn median_and_robust_sigma(v: &mut [f32]) -> Option<(f32, f32)> {
    let med = median_high(v)?;
    let mut dev: Vec<f32> = v.iter().map(|x| (x - med).abs()).collect();
    let mad = median_high(&mut dev)?;
    Some((med, (mad * 1.4826).max(1e-4)))
}

// Luma and gray, all on 14-bit RGB.

/// `RGBToGray`'s weights (0x2a2a34), Rec. 709 luminance rounded to four places.
pub const GRAY_FLEXCOLOR_WEIGHTS: [f64; 3] = [0.2125, 0.7154, 0.0721];

/// FlexColor's `RGBToGray` 0x2a2a34: `trunc(0.2125 R + 0.7154 G + 0.0721 B)`, clamped to 16383.
/// The gray of Gray Modes; bit-exact with FlexColor.
pub fn gray_flexcolor(px: &[u16]) -> u16 {
    let [r, g, b] = GRAY_FLEXCOLOR_WEIGHTS;
    (r * f64::from(px[0]) + g * f64::from(px[1]) + b * f64::from(px[2])).min(16383.0) as u16
}

/// FlexColor's `CColorManager::RGBToY`: CCIR 601 weights in integer thousandths, truncated.
/// The classic sharpener's luminance; bit-exact with FlexColor.
pub fn luma_601(px: &[u16]) -> u16 {
    ((u32::from(px[0]) * 299 + u32::from(px[1]) * 587 + u32::from(px[2]) * 114) / 1000) as u16
}

/// `(R + 2G + B) / 4`, clamped to 16383: a cheap luma for measurements (focus checking) where
/// FlexColor parity does not apply.
pub fn luma_fast(px: &[u16]) -> u16 {
    ((u32::from(px[0]) + 2 * u32::from(px[1]) + u32::from(px[2])) / 4).min(16383) as u16
}

/// Rec. 709 luminance of linear RGB (sRGB primaries).
pub fn luminance_709(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

// 14-bit (and 16-bit) samples to 8-bit.

/// How a 14-bit sample becomes an 8-bit one in TIFF exports.
///
/// FlexColor truncates (`v >> 6`, docs/re/image-pipeline.md section I.6), which darkens every
/// channel by half a code on average. Flexdrum exports round by default. `Dither` adds an 8x8
/// Bayer threshold (0..63, one step is 64 levels of 14 bits) before the shift: the mean is exact
/// (the expected result of `(v + t) >> 6` over the matrix is `v / 64`), and smooth gradients get a
/// fixed, fine pattern instead of bands. It is ordered, not random, so exports are reproducible.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rounding8 {
    /// `v >> 6`, as FlexColor does. For strict FlexColor parity only.
    Truncate,
    /// Nearest code.
    #[default]
    Round,
    /// Ordered (Bayer 8x8) dither.
    Dither,
}

/// 8x8 Bayer matrix, values 0..63.
const BAYER8: [[u8; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

impl Rounding8 {
    /// The 8-bit code of a 14-bit sample at pixel (x, y), on FlexColor's scale (64 levels a
    /// code, so 16383 is 255.98 before rounding).
    pub fn to8(self, v: u16, x: usize, y: usize) -> u8 {
        let v = u32::from(v.min(16383));
        let add = match self {
            Rounding8::Truncate => 0,
            Rounding8::Round => 32,
            Rounding8::Dither => u32::from(BAYER8[y & 7][x & 7]),
        };
        ((v + add) >> 6).min(255) as u8
    }
}

/// `v.round().clamp(0.0, 16383.0) as u16`, without the call to the C library that `f32::round`
/// is on x86 (its baseline has no rounding instruction). For the per-pixel loops.
#[inline]
pub(crate) fn round14(v: f32) -> u16 {
    let v = v.clamp(0.0, 16383.0);
    let i = v as i32;
    (i + i32::from(v - i as f32 >= 0.5)) as u16
}

/// Pixels that the per-pixel engines work on at a time: a step over one block of one channel is
/// a loop the compiler makes SIMD of, and the blocks stay in the fastest cache.
pub(crate) const BLOCK: usize = 256;

/// One channel of a block of pixels.
pub(crate) type Plane = [f32; BLOCK];

/// Channel `c` of a block of pixels through its table of 16384.
#[inline]
pub(crate) fn look_up(table: &[f32], px: &[[u16; 3]], c: usize, out: &mut Plane) {
    let table: &[f32; 16384] = table.try_into().expect("a table per 14-bit sample");
    for (o, p) in out.iter_mut().zip(px) {
        *o = table[usize::from(p[c].min(16383))];
    }
}

/// `table` at the first `n` places `x` (each from 0 to its last index), linearly interpolated.
#[inline]
pub(crate) fn interpolate(table: &[f32], x: &Plane, n: usize, out: &mut Plane) {
    let last = table.len() as i32 - 2;
    let mut at = [0i32; BLOCK];
    let mut frac = [0.0f32; BLOCK];
    for ((at, frac), &x) in at.iter_mut().zip(&mut frac).zip(&x[..n]) {
        *at = (x as i32).min(last);
        *frac = x - *at as f32;
    }
    let mut next = [0.0f32; BLOCK];
    for ((o, next), &i) in out.iter_mut().zip(&mut next).zip(&at[..n]) {
        let i = i as usize;
        (*o, *next) = (table[i], table[i + 1]);
    }
    for ((o, next), frac) in out[..n].iter_mut().zip(&next).zip(&frac) {
        *o += (next - *o) * frac;
    }
}

/// The nearest 8-bit code of a 14-bit sample scaled so 16383 is exactly 255
/// (`round(v * 255 / 16383)`). Contact sheets use it; TIFF exports use [`Rounding8`]'s
/// FlexColor scale, which differs by at most one code.
pub fn to8_full_scale(v: u16) -> u8 {
    ((u32::from(v.min(16383)) * 255 + 8191) / 16383) as u8
}

/// Little CMS's 16 to 8-bit rounding (`FROM_16_TO_8`) of a full 16-bit sample, so an identity
/// transform done by hand matches the CMM.
pub fn to8_from16_lcms(v: u16) -> u8 {
    ((u32::from(v) * 65281 + 8388608) >> 24) as u8
}

// Working buffers.

/// A zeroed working buffer of `len` values. A large one has pages of its own, handed back to the
/// system when it is dropped; a small one is on the heap.
///
/// For the planes a stage works on and drops (#186). macOS's allocator keeps a freed large block
/// resident to reuse for a request of about its size, so a pass whose buffers come in many sizes
/// (a band's planes, the next stage's, the bands' growing lists) ends up holding all of them, and
/// the peak is their sum rather than the largest working set.
pub(crate) struct Pages<T> {
    len: usize,
    store: Store<T>,
}

enum Store<T> {
    Heap(Vec<T>),
    Mapped(memmap2::MmapMut),
}

impl<T: bytemuck::Pod> Pages<T> {
    /// Smaller buffers are on the heap: mapping them costs more than it saves.
    const MAPPED_BYTES: usize = 1 << 20;

    pub(crate) fn zeroed(len: usize) -> Pages<T> {
        let bytes = len * std::mem::size_of::<T>();
        let store = if bytes < Self::MAPPED_BYTES {
            Store::Heap(bytemuck::zeroed_vec(len))
        } else {
            // Anonymous pages start zeroed; only those written become resident.
            Store::Mapped(
                memmap2::MmapMut::map_anon(bytes)
                    .unwrap_or_else(|e| panic!("cannot map a {bytes} byte working buffer: {e}")),
            )
        };
        Pages { len, store }
    }

    /// A copy of `v`.
    pub(crate) fn copy_of(v: &[T]) -> Pages<T> {
        let mut out = Pages::zeroed(v.len());
        out.copy_from_slice(v);
        out
    }

    /// A `w` x `h` plane whose rows `f(y, row)` fills, in bands on every core, like
    /// [`par_fill`].
    pub(crate) fn fill(w: usize, h: usize, f: impl Fn(usize, &mut [T]) + Sync) -> Pages<T>
    where
        T: Send,
    {
        let mut out = Pages::zeroed(w * h);
        fill_rows(&mut out, w, f);
        out
    }
}

impl<T: bytemuck::Pod> Clone for Pages<T> {
    fn clone(&self) -> Pages<T> {
        Pages::copy_of(self)
    }
}

impl<T: bytemuck::Pod + PartialEq> PartialEq for Pages<T> {
    fn eq(&self, other: &Pages<T>) -> bool {
        **self == **other
    }
}

impl<T: bytemuck::Pod + Eq> Eq for Pages<T> {}

impl<T: bytemuck::Pod + std::fmt::Debug> std::fmt::Debug for Pages<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl<T: bytemuck::Pod> std::ops::Deref for Pages<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        match &self.store {
            Store::Heap(v) => v,
            Store::Mapped(m) => &bytemuck::cast_slice(m)[..self.len],
        }
    }
}

impl<T: bytemuck::Pod> std::ops::DerefMut for Pages<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        match &mut self.store {
            Store::Heap(v) => v,
            Store::Mapped(m) => &mut bytemuck::cast_slice_mut(m)[..self.len],
        }
    }
}

// Blur, on a `w` x `h` row-major f32 plane.

/// Widths of three box blurs that together approximate a Gaussian of `sigma`.
pub(crate) fn boxes(sigma: f32) -> [usize; 3] {
    let n = 3.0;
    let ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut wl = ideal.floor() as usize;
    if wl.is_multiple_of(2) {
        wl = wl.saturating_sub(1).max(1);
    }
    let wu = wl + 2;
    let wlf = wl as f32;
    let m = ((12.0 * sigma * sigma - n * wlf * wlf - 4.0 * n * wlf - 3.0 * n) / (-4.0 * wlf - 4.0))
        .round()
        .clamp(0.0, 3.0) as usize;
    [0, 1, 2].map(|i| if i < m { wl } else { wu })
}

/// Box blur of width `2r + 1` along one row, edges clamped: [`box_pass`]'s row.
pub(crate) fn box_row(src: &[f32], out: &mut [f32], r: usize) {
    let w = src.len();
    let norm = 1.0 / (2 * r + 1) as f32;
    let r = r as isize;
    let get = |i: isize| src[i.clamp(0, w as isize - 1) as usize];
    let mut acc: f32 = (-r..=r).map(get).sum();
    for (i, o) in out.iter_mut().enumerate() {
        *o = acc * norm;
        acc += get(i as isize + r + 1) - get(i as isize - r);
    }
}

/// Box blur of width `2r + 1` along rows (`horizontal`) or columns, edges clamped. Rows (or
/// columns) are split over the worker pool; each is summed in the same order as on one.
pub(crate) fn box_pass(src: &[f32], w: usize, h: usize, r: usize, horizontal: bool) -> Pages<f32> {
    if r == 0 {
        return Pages::copy_of(src);
    }
    if horizontal {
        return Pages::fill(w, h, |y, out| box_row(&src[y * w..(y + 1) * w], out, r));
    }
    let norm = 1.0 / (2 * r + 1) as f32;
    let r = r as isize;
    // Columns, in strips of `cols` (bands of the transposed image), each strip running down the
    // rows with one sum per column.
    let mut out = Pages::zeroed(src.len());
    let cols = band_rows(h, w).max(1);
    let mut strips: Vec<Vec<&mut [f32]>> = (0..w.div_ceil(cols)).map(|_| Vec::new()).collect();
    for row in out.chunks_exact_mut(w) {
        for (strip, part) in strips.iter_mut().zip(row.chunks_mut(cols)) {
            strip.push(part);
        }
    }
    let column = |x0: usize, rows: Vec<&mut [f32]>| {
        let get = |x: usize, i: isize| src[i.clamp(0, h as isize - 1) as usize * w + x];
        let mut acc: Vec<f32> = (x0..(x0 + cols).min(w))
            .map(|x| (-r..=r).map(|i| get(x, i)).sum())
            .collect();
        for (i, row) in rows.into_iter().enumerate() {
            for ((x, o), acc) in (x0..).zip(row).zip(&mut acc) {
                *o = *acc * norm;
                *acc += get(x, i as isize + r + 1) - get(x, i as isize - r);
            }
        }
    };
    flexdrum_pool::map(strips.into_iter().enumerate(), |(k, rows)| {
        column(k * cols, rows)
    });
    out
}

/// Gaussian blur of `sigma` pixels, approximated by three box blurs each way ([`boxes`]),
/// edges clamped.
pub(crate) fn gaussian_blur(src: &[f32], w: usize, h: usize, sigma: f32) -> Pages<f32> {
    let mut v: Option<Pages<f32>> = None;
    for b in boxes(sigma) {
        let r = (b - 1) / 2;
        let along = box_pass(v.as_deref().unwrap_or(src), w, h, r, true);
        v = Some(box_pass(&along, w, h, r, false));
    }
    v.unwrap_or_else(|| Pages::copy_of(src))
}

/// Rows (and columns) of context either side that [`gaussian_blur_exact`] of `sigma` reads.
pub(crate) fn gaussian_reach(sigma: f32) -> usize {
    (3.0 * sigma.max(0.0)).ceil() as usize
}

/// Gaussian blur of `sigma` pixels with true taps out to [`gaussian_reach`], edges clamped. Each
/// output is a sum in a fixed order over its neighbors, so a band of rows blurred with
/// `gaussian_reach` rows of context on each side matches the whole plane bit for bit (the box
/// approximation's running sums do not).
pub(crate) fn gaussian_blur_exact(src: &[f32], w: usize, h: usize, sigma: f32) -> Pages<f32> {
    let reach = gaussian_reach(sigma);
    if reach == 0 || w == 0 || h == 0 {
        return Pages::copy_of(src);
    }
    let taps: Vec<f32> = (-(reach as isize)..=reach as isize)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = taps.iter().sum();
    let taps: Vec<f32> = taps.iter().map(|t| t / sum).collect();
    let r = reach as isize;
    // Tap by tap over a whole row, its ends repeated, so the compiler makes SIMD of it; each
    // output still adds its taps in order.
    let mut along = Pages::zeroed(w * h);
    par_rows(&mut along, w, band_rows(w, h), |y0, band: &mut [f32]| {
        let mut row = vec![0.0f32; w + 2 * reach];
        for (y, out) in (y0..).zip(band.chunks_exact_mut(w)) {
            let line = &src[y * w..(y + 1) * w];
            row[..reach].fill(line[0]);
            row[reach..reach + w].copy_from_slice(line);
            row[reach + w..].fill(line[w - 1]);
            for (i, t) in taps.iter().enumerate() {
                for (o, v) in out.iter_mut().zip(&row[i..i + w]) {
                    *o += t * v;
                }
            }
        }
    });
    Pages::fill(w, h, |y, out: &mut [f32]| {
        out.fill(0.0);
        for (i, t) in (-r..=r).zip(&taps) {
            let yy = (y as isize + i).clamp(0, h as isize - 1) as usize;
            for (o, v) in out.iter_mut().zip(&along[yy * w..(yy + 1) * w]) {
                *o += t * v;
            }
        }
    })
}

/// `src` (`w` wide) through `taps`, `step` pixels apart, along rows and then columns into `out`.
/// `along` is room to work in. Edges are clamped. On this thread only, for planes the size of a tile.
pub(crate) fn blur_spaced(
    src: &[f32],
    out: &mut [f32],
    along: &mut [f32],
    w: usize,
    taps: &[f32],
    step: usize,
) {
    let (h, r) = (src.len() / w, taps.len() / 2 * step);
    let mut line = vec![0.0f32; w + 2 * r];
    for (src, along) in src.chunks_exact(w).zip(along.chunks_exact_mut(w)) {
        line[..r].fill(src[0]);
        line[r..r + w].copy_from_slice(src);
        line[r + w..].fill(src[w - 1]);
        along.fill(0.0);
        for (i, t) in taps.iter().enumerate() {
            for (a, v) in along.iter_mut().zip(&line[i * step..]) {
                *a += t * v;
            }
        }
    }
    for (y, out) in out.chunks_exact_mut(w).enumerate() {
        out.fill(0.0);
        for (i, t) in taps.iter().enumerate() {
            let yy = (y + i * step).saturating_sub(r).min(h - 1);
            for (o, v) in out.iter_mut().zip(&along[yy * w..][..w]) {
                *o += t * v;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic samples with repeats, negative zero, both signs and wide magnitudes, so the
    /// selections meet ties and `total_cmp`'s ordering of -0 and +0.
    fn samples(seed: u64, n: usize) -> Vec<f32> {
        let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                match s % 7 {
                    0 => 0.0,
                    1 => -0.0,
                    2 => 1.5,
                    _ => ((s >> 11) as f32 / (1u64 << 53) as f32 - 0.5) * 1e3,
                }
            })
            .collect()
    }

    fn sorted(v: &[f32]) -> Vec<f32> {
        let mut s = v.to_vec();
        s.sort_by(f32::total_cmp);
        s
    }

    /// The copies each helper replaced, verbatim, as oracles.
    mod old {
        pub fn percentile_sharpness(v: &mut [f32], q: f32) -> Option<f32> {
            if v.is_empty() {
                return None;
            }
            let i = ((v.len() - 1) as f32 * q).round() as usize;
            let (_, x, _) = v.select_nth_unstable_by(i, f32::total_cmp);
            Some(*x)
        }
        pub fn percentile_detect(v: &mut [f32], q: f32) -> Option<f32> {
            if v.is_empty() {
                return None;
            }
            v.sort_by(f32::total_cmp);
            Some(v[((v.len() - 1) as f32 * q).round() as usize])
        }
        pub fn percentile_negative(sorted: &[f32], p: f32) -> f32 {
            if sorted.is_empty() {
                return 0.0;
            }
            let i = ((sorted.len() - 1) as f32 * p / 100.0).round() as usize;
            sorted[i.min(sorted.len() - 1)]
        }
        pub fn median_exposure(v: &mut [f32]) -> f32 {
            if v.is_empty() {
                return 0.0;
            }
            v.sort_by(f32::total_cmp);
            let m = v.len() / 2;
            if v.len().is_multiple_of(2) {
                (v[m - 1] + v[m]) / 2.0
            } else {
                v[m]
            }
        }
        pub fn median_film_guess(v: &mut [f32]) -> f32 {
            v.sort_by(|a, b| a.total_cmp(b));
            v[v.len() / 2]
        }
        pub fn noise_dust(s: &mut [f32]) -> (f32, f32) {
            let mid = s.len() / 2;
            let med = *s.select_nth_unstable_by(mid, f32::total_cmp).1;
            let mut dev: Vec<f32> = s.iter().map(|x| (x - med).abs()).collect();
            let mad = *dev.select_nth_unstable_by(mid, f32::total_cmp).1;
            (med, (mad * 1.4826).max(1e-4))
        }
        pub fn gray(px: &[u16]) -> u16 {
            (0.2125 * f64::from(px[0]) + 0.7154 * f64::from(px[1]) + 0.0721 * f64::from(px[2]))
                .min(16383.0) as u16
        }
    }

    const SIZES: [usize; 12] = [1, 2, 3, 4, 5, 7, 8, 16, 99, 100, 1001, 4096];

    #[test]
    fn empty_inputs_have_no_statistic() {
        assert_eq!(percentile(&mut [], 0.5), None);
        assert_eq!(percentile_sorted_pct(&[], 50.0), None);
        assert_eq!(median(&mut []), None);
        assert_eq!(median_high(&mut []), None);
        assert_eq!(median_and_robust_sigma(&mut []), None);
        assert_eq!(old::percentile_negative(&[], 50.0), 0.0);
        assert_eq!(old::median_exposure(&mut []), 0.0);
    }

    #[test]
    fn percentile_matches_both_old_copies() {
        for (k, n) in SIZES.into_iter().enumerate() {
            let v = samples(k as u64, n);
            for q in [0.0, 0.1, 0.25, 0.5, 0.75, 0.9, 0.97, 1.0] {
                let new = percentile(&mut v.clone(), q).map(f32::to_bits);
                let a = old::percentile_sharpness(&mut v.clone(), q).map(f32::to_bits);
                let b = old::percentile_detect(&mut v.clone(), q).map(f32::to_bits);
                assert_eq!(new, a, "n {n} q {q}");
                assert_eq!(new, b, "n {n} q {q}");
            }
        }
        // Past 1 the old copies indexed out of bounds; the new one stops at the largest.
        assert_eq!(percentile(&mut [3.0, 1.0, 2.0], 2.0), Some(3.0));
    }

    #[test]
    fn percentile_sorted_pct_matches_the_negative_fit_copy() {
        for (k, n) in SIZES.into_iter().enumerate() {
            let s = sorted(&samples(k as u64 + 100, n));
            for p in [
                0.0, 0.05, 0.1, 0.5, 1.0, 2.5, 50.0, 97.5, 99.5, 99.9, 99.95, 100.0, 150.0,
            ] {
                let new = percentile_sorted_pct(&s, p).map(f32::to_bits);
                let old = old::percentile_negative(&s, p).to_bits();
                assert_eq!(new, Some(old), "n {n} p {p}");
            }
        }
    }

    #[test]
    fn median_averages_the_middle_pair_like_the_exposure_copy() {
        for (k, n) in SIZES.into_iter().enumerate() {
            let v = samples(k as u64 + 200, n);
            let new = median(&mut v.clone()).map(f32::to_bits);
            let old = old::median_exposure(&mut v.clone()).to_bits();
            assert_eq!(new, Some(old), "n {n}");
        }
        assert_eq!(median(&mut [4.0, 1.0, 3.0, 2.0]), Some(2.5));
        assert_eq!(median(&mut [4.0, 1.0, 3.0]), Some(3.0));
    }

    #[test]
    fn median_high_is_the_upper_middle_like_the_sorting_copies() {
        for (k, n) in SIZES.into_iter().enumerate() {
            let v = samples(k as u64 + 300, n);
            let new = median_high(&mut v.clone()).map(f32::to_bits);
            assert_eq!(new, Some(old::median_film_guess(&mut v.clone()).to_bits()));
            // roll's median_base and dx's frame index: sorted, then `[len / 2]`.
            assert_eq!(new, Some(sorted(&v)[n / 2].to_bits()), "n {n}");
            // detect's median was its percentile at 0.5, which rounds half up to the same rank.
            assert_eq!(
                new,
                percentile(&mut v.clone(), 0.5).map(f32::to_bits),
                "n {n}"
            );
        }
        assert_eq!(median_high(&mut [4.0, 1.0, 3.0, 2.0]), Some(3.0));
    }

    #[test]
    fn robust_sigma_matches_the_dust_copies() {
        for (k, n) in SIZES.into_iter().enumerate() {
            let v = samples(k as u64 + 400, n);
            let (m, s) = median_and_robust_sigma(&mut v.clone()).unwrap();
            let (om, os) = old::noise_dust(&mut v.clone());
            assert_eq!(
                (m.to_bits(), s.to_bits()),
                (om.to_bits(), os.to_bits()),
                "n {n}"
            );
        }
        // Flat input: no spread, floored.
        assert_eq!(median_and_robust_sigma(&mut [2.0; 9]), Some((2.0, 1e-4)));
    }

    #[test]
    fn gray_flexcolor_is_bit_exact_with_the_old_gray() {
        for r in (0..=16383u16).step_by(97).chain([16383, 20000, u16::MAX]) {
            for g in (0..=16383u16).step_by(331).chain([16383, u16::MAX]) {
                for b in [0, 1, 2, 63, 8191, 16382, 16383, u16::MAX] {
                    let px = [r, g, b];
                    assert_eq!(gray_flexcolor(&px), old::gray(&px), "{px:?}");
                }
            }
        }
        // The DNG writes the same weights as f32.
        assert_eq!(
            GRAY_FLEXCOLOR_WEIGHTS.map(|w| w as f32),
            [0.2125f32, 0.7154, 0.0721]
        );
    }

    #[test]
    fn the_three_lumas_differ_where_they_should() {
        let px = [10000, 5000, 2000];
        assert_eq!(gray_flexcolor(&px), 5846);
        assert_eq!(luma_601(&px), 6153);
        assert_eq!(luma_fast(&px), 5500);
        for f in [gray_flexcolor, luma_601, luma_fast] {
            assert_eq!(f(&[0, 0, 0]), 0);
            assert_eq!(f(&[16383; 3]), 16383);
        }
        assert_eq!(luma_fast(&[u16::MAX; 3]), 16383);
        assert_eq!(gray_flexcolor(&[u16::MAX; 3]), 16383);
        // RGBToY does not clamp: above 14 bits it passes through.
        assert_eq!(luma_601(&[20000; 3]), 20000);
    }

    #[test]
    fn eight_bit_conversions_keep_their_scales() {
        // Full scale and FlexColor's scale agree at the ends, and differ by at most one between.
        for v in [0u16, 16383, u16::MAX] {
            assert_eq!(to8_full_scale(v), Rounding8::Round.to8(v, 0, 0));
        }
        for v in 0..=16383u16 {
            let (a, b) = (to8_full_scale(v), Rounding8::Round.to8(v, 0, 0));
            assert!(a.abs_diff(b) <= 1, "{v}: {a} {b}");
            assert_eq!(
                to8_full_scale(v),
                ((u32::from(v) * 255 + 8191) / 16383) as u8
            );
        }
        assert_eq!(to8_full_scale(8191), 127);
        assert_eq!(Rounding8::Round.to8(8191, 0, 0), 128);
        // Little CMS: 0x0101 steps land exactly on codes.
        for c in 0..=255u16 {
            assert_eq!(to8_from16_lcms(c * 257), c as u8);
        }
        assert_eq!(to8_from16_lcms(128), 0);
        assert_eq!(to8_from16_lcms(129), 1);
    }

    #[test]
    fn pages_hold_zeroed_values_on_the_heap_or_mapped_and_fill_like_par_fill() {
        // Under and over the mapping threshold.
        for (w, h) in [(37, 23), (1500, 400)] {
            let mut p = Pages::<f32>::zeroed(w * h);
            assert_eq!(p.len(), w * h);
            assert!(p.iter().all(|&v| v == 0.0));
            p[w * h - 1] = 2.0;
            assert_eq!(p[w * h - 1], 2.0);
            let f = |y: usize, row: &mut [f32]| {
                for (x, o) in row.iter_mut().enumerate() {
                    *o = (x * 3 + y) as f32;
                }
            };
            assert_eq!(*Pages::fill(w, h, f), *crate::pipeline::par_fill(w, h, f));
            assert_eq!(*Pages::copy_of(&p), *p);
        }
        assert!(Pages::<u8>::zeroed(0).is_empty());
    }

    #[test]
    fn gaussian_blur_keeps_a_flat_field_and_the_mean() {
        let (w, h) = (37, 23);
        let flat = gaussian_blur(&vec![0.5; w * h], w, h, 3.0);
        assert!(flat.iter().all(|v| (v - 0.5).abs() < 1e-6));
        let mut v = vec![0.0; w * h];
        v[11 * w + 18] = 1.0;
        let b = gaussian_blur(&v, w, h, 2.0);
        let sum: f32 = b.iter().sum();
        assert!((sum - 1.0).abs() < 1e-4, "{sum}");
        assert!(b[11 * w + 18] > b[11 * w + 21] && b[11 * w + 21] > b[11 * w + 24]);
        // Rows and columns blur alike.
        assert!((b[11 * w + 21] - b[14 * w + 18]).abs() < 1e-6);
    }

    #[test]
    fn exact_gaussian_keeps_a_flat_field_and_matches_in_bands() {
        let (w, h, sigma) = (23, 40, 1.7);
        let flat = gaussian_blur_exact(&vec![0.25; w * h], w, h, sigma);
        assert!(flat.iter().all(|v| (v - 0.25).abs() < 1e-6));
        let v = samples(7, w * h)
            .iter()
            .map(|x| x.abs().min(10.0))
            .collect::<Vec<_>>();
        let whole = gaussian_blur_exact(&v, w, h, sigma);
        let reach = gaussian_reach(sigma);
        // Rows 12..30 from a band with `reach` rows of context each side.
        let (y0, y1) = (12 - reach, 30 + reach);
        let band = gaussian_blur_exact(&v[y0 * w..y1 * w], w, y1 - y0, sigma);
        assert_eq!(&band[reach * w..(reach + 18) * w], &whole[12 * w..30 * w]);
    }

    #[test]
    fn box_widths_approximate_the_gaussian() {
        for sigma in [0.6f32, 1.0, 2.5, 8.0] {
            let b = boxes(sigma);
            let var: f32 = b.iter().map(|&w| ((w * w) as f32 - 1.0) / 12.0).sum();
            assert!((var.sqrt() - sigma).abs() < 0.6, "sigma {sigma}: {b:?}");
        }
    }

    #[test]
    fn round14_is_round_then_clamp() {
        let old = |v: f32| v.round().clamp(0.0, 16383.0) as u16;
        for i in 0..16384 {
            for v in [0.0, 0.25, 0.5, 0.75].map(|f| i as f32 + f) {
                for v in [v.next_down(), v, v.next_up(), -v] {
                    assert_eq!(round14(v), old(v), "{v}");
                }
            }
        }
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e9, -1e9] {
            assert_eq!(round14(v), old(v), "{v}");
        }
    }

    /// Row by row equals each output summed on its own, taps in order, as it was first written.
    #[test]
    fn exact_blur_rows_match_pixel_sums() {
        for (w, h, sigma) in [(1, 3, 1.0), (5, 4, 2.2), (97, 11, 1.3)] {
            let v: Vec<f32> = samples(w as u64, w * h).iter().map(|x| x.abs()).collect();
            let r = gaussian_reach(sigma) as isize;
            let taps: Vec<f32> = (-r..=r)
                .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
                .collect();
            let sum: f32 = taps.iter().sum();
            let blur = |src: &[f32], x: usize, y: usize, along: bool| -> f32 {
                let mut acc = 0.0;
                for (i, t) in (-r..=r).zip(&taps) {
                    let at = |p: usize, n: usize| (p as isize + i).clamp(0, n as isize - 1);
                    let k = if along {
                        y * w + at(x, w) as usize
                    } else {
                        at(y, h) as usize * w + x
                    };
                    acc += t / sum * src[k];
                }
                acc
            };
            let each = |src: &[f32], along: bool| -> Vec<f32> {
                (0..w * h).map(|k| blur(src, k % w, k / w, along)).collect()
            };
            let want = each(&each(&v, true), false);
            let got = gaussian_blur_exact(&v, w, h, sigma);
            assert_eq!(&got[..], &want[..], "{w}x{h} {sigma}");
        }
    }
}
