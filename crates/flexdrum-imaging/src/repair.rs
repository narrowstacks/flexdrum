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
//!
//! The growth and repair passes read pixels they marked or filled earlier in the scan, so a mark
//! can carry its effect down a scratch or a column of blots as far as they go: no band of rows
//! with a fixed context repairs like the whole image. A banded export finds the [`Patch`] on the
//! whole image (holding only the pixels it writes) and applies it band by band.

use crate::helpers::Pages;
use crate::image::Image;
use crate::pipeline::{band_rows, par_fill, par_rows};

mod fill_cache;
mod texture;

pub(crate) use fill_cache::boxes;
pub use fill_cache::{FillCache, PixelBox};

/// Pixel states, FlexColor's `ePixStateType` values.
pub mod state {
    pub const CLEAN: u8 = 0;
    /// Scratch marks from Flexdrum's detector (FlexColor's scratch directions are 2 to 5).
    pub const SCRATCH: u8 = 2;
    /// Found by the detection test.
    pub const DUST: u8 = 8;
    /// Added by the growth passes.
    pub const GROWN: u8 = 9;
    /// Marked with the brush (`dust_edits`); repaired like scratches, across runs.
    pub const BRUSH: u8 = 16;
    /// A flag on a detected state: the user rejected the spot (`dust_edits`), so it shows but
    /// is not repaired.
    pub const REJECTED: u8 = 32;

    /// Whether `s` is a mark the detector made and the user has not rejected.
    pub fn detected(s: u8) -> bool {
        s != CLEAN && s != BRUSH && !rejected(s)
    }

    /// Whether `s` is a rejected mark.
    pub fn rejected(s: u8) -> bool {
        s & REJECTED != 0
    }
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

/// A [`Mask`] held compactly, for whole-scan repairs: a bit per pixel, set where it is marked,
/// and the states of the marked pixels only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marks {
    pub width: usize,
    pub height: usize,
    /// Bit `i % 64` of word `i / 64`: pixel `i` (in raster order) is marked. In pages of its
    /// own: a scan's is several megabytes, freed once the repair is planned (#186).
    bits: Pages<u64>,
    /// The marked pixels in raster order, and their states.
    at: Vec<usize>,
    states: Vec<u8>,
}

impl Marks {
    /// Nothing marked.
    pub fn new(width: usize, height: usize) -> Marks {
        Marks::from_sorted(width, height, Vec::new(), Vec::new())
    }

    /// `at` in raster order, each with its state (none clean).
    pub(crate) fn from_sorted(
        width: usize,
        height: usize,
        at: Vec<usize>,
        states: Vec<u8>,
    ) -> Marks {
        let mut bits = Pages::zeroed((width * height).div_ceil(64));
        for &i in &at {
            bits[i / 64] |= 1 << (i % 64);
        }
        Marks {
            width,
            height,
            bits,
            at,
            states,
        }
    }

    /// The marks of a mask.
    pub fn of(mask: &Mask) -> Marks {
        let m = &mask.data;
        let at = par_find(mask.width, mask.height, |i| m[i] != state::CLEAN);
        let states = at.iter().map(|&i| m[i]).collect();
        Marks::from_sorted(mask.width, mask.height, at, states)
    }

    /// The same marks, a state per pixel.
    pub fn to_mask(&self) -> Mask {
        let mut m = Mask::new(self.width, self.height);
        for (&i, &s) in self.at.iter().zip(&self.states) {
            m.data[i] = s;
        }
        m
    }

    /// Whether pixel `i` (in raster order) is unmarked.
    pub fn clean(&self, i: usize) -> bool {
        self.bits[i / 64] >> (i % 64) & 1 == 0
    }

    /// The state of pixel `i` (in raster order).
    pub fn state(&self, i: usize) -> u8 {
        if self.clean(i) {
            return state::CLEAN;
        }
        self.states[self.at.partition_point(|&j| j < i)]
    }

    /// The marks the repair fills: these without the rejected ones; None when none is rejected.
    pub fn to_fill(&self) -> Option<Marks> {
        if !self.states.iter().any(|&s| state::rejected(s)) {
            return None;
        }
        let (at, states) = self
            .at
            .iter()
            .zip(&self.states)
            .filter(|&(_, &s)| !state::rejected(s))
            .map(|(&i, &s)| (i, s))
            .unzip();
        Some(Marks::from_sorted(self.width, self.height, at, states))
    }

    fn mark(&mut self, i: usize) {
        self.bits[i / 64] |= 1 << (i % 64);
    }

    /// Number of marked pixels.
    pub fn marked(&self) -> usize {
        self.at.len()
    }

    /// The detected spots and the rejected ones ([`crate::dust_edits::count_marked`]).
    pub fn spots(&self) -> (usize, usize) {
        crate::dust_edits::count_marked((self.width, self.height), &self.at, &self.states)
    }

    /// The marked pixels in raster order, and their states.
    pub fn into_marked(self) -> (Vec<usize>, Vec<u8>) {
        (self.at, self.states)
    }

    /// Sets pixel `i` to state `s` for each `(i, s)` of `changes`, later ones winning.
    pub fn set(&mut self, mut changes: Vec<(usize, u8)>) {
        if changes.is_empty() {
            return;
        }
        // Stable, so the last change of each pixel stays last.
        changes.sort_by_key(|&(i, _)| i);
        let mut last: Vec<(usize, u8)> = Vec::with_capacity(changes.len());
        for c in changes {
            match last.last_mut() {
                Some(l) if l.0 == c.0 => *l = c,
                _ => last.push(c),
            }
        }
        let mut old = self
            .at
            .iter()
            .copied()
            .zip(self.states.iter().copied())
            .peekable();
        let mut merged = Vec::with_capacity(self.at.len() + last.len());
        for (j, s) in last {
            while let Some(o) = old.next_if(|&(i, _)| i < j) {
                merged.push(o);
            }
            old.next_if(|&(i, _)| i == j);
            merged.push((j, s));
        }
        merged.extend(old);
        let (at, states) = merged
            .into_iter()
            .filter(|&(_, s)| s != state::CLEAN)
            .unzip();
        *self = Marks::from_sorted(self.width, self.height, at, states);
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

/// How the repair fills the marked pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Fill {
    /// FlexColor's `Repair`: neighbor means and interpolation along rows or columns.
    #[default]
    FlexColor,
    /// Healing from nearby clean film, grain included ([`texture`]).
    Texture,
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
    pub fill: Fill,
}

impl Params {
    /// Whether the stage changes anything.
    pub fn active(&self) -> bool {
        self.finds_dust() || self.grain
    }

    fn finds_dust(&self) -> bool {
        self.level > 0.0 && radius(self.dpi) > 0
    }

    /// Rows of context above and below a band that [`Patch::apply`] needs: the grain filter's.
    pub fn margin(&self) -> usize {
        usize::from(self.grain)
    }
}

/// Longest vertical run the repair interpolates across, FlexColor's chunk length (`GetLength`).
fn run_limit(r: usize) -> usize {
    2 * r + 50
}

/// [`to_work`] of every 14-bit value: the repair reads the scan through it.
static WORK: [u16; 16384] = {
    let mut t = [0; 16384];
    let mut v = 0;
    while v < 16384 {
        t[v] = ((v as u32 * 65535 + 8191) / 16383) as u16;
        v += 1;
    }
    t
};

/// Linear 14-bit to the 16-bit working scale, and back.
pub(crate) fn to_work(v: u16) -> u16 {
    WORK[usize::from(v.min(16383))]
}

fn from_work(v: u16) -> u16 {
    ((u32::from(v) * 16383 + 32767) / 65535) as u16
}

/// Runs the stage on linear 14-bit RGB: finds dust (or uses `mask` when given, e.g. from
/// Flexdrum's own detector), repairs it, then applies the grain filter. Returns the repaired
/// image and the mask used. The same as [`Patch::find`] then [`Patch::apply`], on a full-size
/// working copy (faster when the copy is affordable). The detection test, the grain filter and
/// the conversions run on every core; the growth passes and the repair, whose pixels depend on
/// ones they changed earlier in the scan, run on one.
pub fn apply(linear: &Image, p: &Params, mask: Option<Mask>) -> (Image, Mask) {
    let (w, h) = (linear.width, linear.height);
    let mask = find_mask(linear, p, mask);
    let marks = Marks::of(&mask);
    let marks = marks.to_fill().unwrap_or(marks);
    if p.fill == Fill::Texture {
        let (patch, _) = Patch::find(linear, p, Some(marks));
        return (patch.apply(linear, 0, p), mask);
    }
    let mut work = Dense {
        buf: par_fill(w * 3, h, |y, row| {
            for (o, &v) in row.iter_mut().zip(linear.row(y)) {
                *o = to_work(v);
            }
        }),
        done: vec![false; w * h],
    };
    let all: Vec<usize> = (0..marks.at.len()).collect();
    repair(&mut work, &marks, &all, run_limit(radius(p.dpi)));
    let Dense { mut buf, done } = work;
    if p.grain {
        grain_filter(&mut buf, w, h);
    }
    let out = par_fill(w * 3, h, |y, row| {
        let src = linear.row(y);
        for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let i = y * w + x;
            *px = if p.grain || done[i] {
                [0, 1, 2].map(|c| from_work(buf[i * 3 + c]))
            } else {
                [src[x * 3], src[x * 3 + 1], src[x * 3 + 2]]
            };
        }
    });
    (Image::from_interleaved(w, out), mask)
}

/// The mask a repair uses: `mask` when given, else [`detect`].
fn find_mask(linear: &Image, p: &Params, mask: Option<Mask>) -> Mask {
    mask.unwrap_or_else(|| detect(linear, p))
}

/// The mask the repair finds itself: the dust FlexColor's test finds, or none when `p` finds no
/// dust.
pub fn detect(linear: &Image, p: &Params) -> Mask {
    detect_marks(linear, p).to_mask()
}

/// [`detect`], held as [`Marks`] throughout.
pub fn detect_marks(linear: &Image, p: &Params) -> Marks {
    if p.finds_dust() {
        find_marks(linear, radius(p.dpi), p.level)
    } else {
        Marks::new(linear.width, linear.height)
    }
}

/// The pixels a dust repair writes, in the 16-bit working scale, in raster order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Patch {
    /// Width of the scan the patch was found on.
    width: usize,
    at: Vec<usize>,
    px: Vec<[u16; 3]>,
}

impl Patch {
    /// [`apply`]'s repair on the whole of `linear`, keeping only the pixels written (no
    /// full-size copy): `marks` are the damaged pixels, or None to [`detect`] them (no full-size
    /// mask either). Rejected marks show but are left as they are. Returns the patch and the
    /// marks used.
    pub fn find(linear: &Image, p: &Params, marks: Option<Marks>) -> (Patch, Marks) {
        Patch::find_kept(linear, p, marks, None)
    }

    /// [`Patch::find`], reusing the fills `cache` kept from an earlier repair of `linear` where
    /// the marks they read are unchanged, and keeping this one's there: a dust edit refills
    /// only what it touched. The patch is the same as without the cache.
    pub fn find_kept(
        linear: &Image,
        p: &Params,
        marks: Option<Marks>,
        cache: Option<&FillCache>,
    ) -> (Patch, Marks) {
        let marks = marks.unwrap_or_else(|| detect_marks(linear, p));
        let patch = match marks.to_fill() {
            Some(fill) => Patch::fill(linear, p, &fill, cache),
            None => Patch::fill(linear, p, &marks, cache),
        };
        (patch, marks)
    }

    /// The repair of `marks` on `linear`.
    fn fill(linear: &Image, p: &Params, marks: &Marks, cache: Option<&FillCache>) -> Patch {
        let (at, px) = if p.fill == Fill::Texture {
            texture::fill(linear, marks, cache)
        } else {
            fill_cache::flexcolor(linear, marks, run_limit(radius(p.dpi)), cache)
        };
        Patch {
            width: linear.width,
            at,
            px,
        }
    }

    /// Boxes of scan pixels this patch writes differently from `before` (a patch of the same
    /// scan): what an edit changed. The grain filter spreads a change by a pixel.
    pub fn changed(&self, before: &Patch) -> Vec<PixelBox> {
        fill_cache::changed(self.width, (&self.at, &self.px), (&before.at, &before.px))
    }

    /// Number of pixels the patch writes.
    pub fn len(&self) -> usize {
        self.at.len()
    }

    pub fn is_empty(&self) -> bool {
        self.at.is_empty()
    }

    /// Rows `y0..` of the scan the patch was found on (`rows`, linear 14-bit) with the patch
    /// written and the grain filter applied as `p` asks. The grain filter leaves the first and
    /// last row of `rows` alone, as at the edges of the scan: give [`Params::margin`] rows of
    /// context. The conversions and the grain filter run on every core.
    pub fn apply(&self, rows: &Image, y0: usize, p: &Params) -> Image {
        self.apply_part(rows, (0, y0), p)
    }

    /// [`Patch::apply`] on `part`, the pixels of the scan from column `x0` and row `y0`. The
    /// grain filter leaves the edges of `part` alone or filters them only vertically, as at the
    /// edges of the scan: give [`Params::margin`] pixels of context on every side.
    pub fn apply_part(&self, part: &Image, (x0, y0): (usize, usize), p: &Params) -> Image {
        let (w, h) = (part.width, part.height);
        let mut buf = if p.grain {
            par_fill(w * 3, h, |y, row| {
                for (o, &v) in row.iter_mut().zip(part.row(y)) {
                    *o = to_work(v);
                }
            })
        } else {
            part.data.clone()
        };
        for y in 0..h {
            let lo = (y0 + y) * self.width + x0;
            let span =
                self.at.partition_point(|&i| i < lo)..self.at.partition_point(|&i| i < lo + w);
            for (&i, px) in self.at[span.clone()].iter().zip(&self.px[span]) {
                let o = (y * w + i - lo) * 3;
                let px = if p.grain { *px } else { px.map(from_work) };
                buf[o..o + 3].copy_from_slice(&px);
            }
        }
        if p.grain {
            grain_filter(&mut buf, w, h);
            par_rows(&mut buf, w * 3, band_rows(w, h), |_, band| {
                band.iter_mut().for_each(|v| *v = from_work(*v));
            });
        }
        Image {
            width: w,
            height: h,
            data: buf,
        }
    }
}

/// Smallest `s` with `2^s >= n`: FlexColor shifts samples right by this before summing windows.
fn presum_shift(n: usize) -> u32 {
    let mut s = 0;
    while (1usize << s) < n {
        s += 1;
    }
    s
}

/// `FindDustAndScratch` without the scratch tracer, then the two growth passes, on linear 14-bit
/// RGB (read in the working scale). `level` is DustLevel / 100.
pub fn find_dust(linear: &Image, r: usize, level: f64) -> Mask {
    find_marks(linear, r, level).to_mask()
}

/// [`find_dust`] as [`Marks`], with no full-size mask on the way.
fn find_marks(linear: &Image, r: usize, level: f64) -> Marks {
    let (w, h) = (linear.width, linear.height);
    let n = 2 * r + 1;
    if r == 0 || w < n || h < n + 1 {
        return Marks::new(w, h);
    }
    let nn = (n * n) as f64;
    let shift = presum_shift(n);
    let k = (1.0 - level) * 4.0;
    let kk = k * k / (nn - 1.0);
    let at = |x: usize, y: usize, c: usize| {
        u32::from(to_work(linear.data[(y * w + x) * 3 + c]) >> shift)
    };

    // Rows are tested in bands, each on its own core. A band starts its column sums (of the
    // samples and their squares over the window's rows) afresh; they are exact integers, so
    // they equal the running sums of one pass.
    let dust = par_collect(w, h, |y0, y1| {
        let mut found = Vec::new();
        // FlexColor updates the column sums before testing, so its first tested row is r + 1.
        let first = y0.max(r + 1);
        let end = y1.min(h - r);
        if first >= end {
            return found;
        }
        let mut sum = vec![0u32; w * 3];
        let mut sq = vec![0u32; w * 3];
        for y in first - r - 1..first + r {
            for i in 0..w * 3 {
                let v = at(i / 3, y, i % 3);
                sum[i] += v;
                sq[i] += v * v;
            }
        }
        for y in first..end {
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
                    found.push(y * w + x);
                }
                for c in 0..3 {
                    s[c] -= f64::from(sum[(x - r) * 3 + c]);
                    q[c] -= f64::from(sq[(x - r) * 3 + c]);
                }
            }
        }
        found
    });
    grow(linear, dust, w, h, r, k)
}

/// Indices `i` of a `w` x `h` image where `f(i)` holds, in raster order, found on the pool.
fn par_find(w: usize, h: usize, f: impl Fn(usize) -> bool + Sync) -> Vec<usize> {
    par_collect(w, h, |y0, y1| (y0 * w..y1 * w).filter(|&i| f(i)).collect())
}

/// `f(y0, y1)` for bands of rows `y0..y1` of a `w` x `h` image, on the pool, concatenated
/// from the top.
fn par_collect<T: Send>(w: usize, h: usize, f: impl Fn(usize, usize) -> Vec<T> + Sync) -> Vec<T> {
    let rows = band_rows(w, h).max(1);
    flexdrum_pool::map((0..h).step_by(rows), |y0| f(y0, (y0 + rows).min(h)))
        .into_iter()
        .flatten()
        .collect()
}

/// The two growth passes after detection, on the marks of `dust` (raster order). Each visits,
/// in raster order, only the pixels it could mark: clean pixels off the border beside a mark.
/// Its result at a pixel depends on pixels it marked earlier in the scan, so the visits run on
/// one core.
fn grow(linear: &Image, dust: Vec<usize>, w: usize, h: usize, r: usize, k: f64) -> Marks {
    let states = vec![state::DUST; dust.len()];
    let mut marks = Marks::from_sorted(w, h, dust, states);
    if w < 3 || h < 3 {
        return marks;
    }
    let red = |x: usize, y: usize| f64::from(to_work(linear.data[(y * w + x) * 3]));
    // Clean pixels off the border with a marked 4-neighbor among `from`, in raster order.
    let beside = |marks: &Marks, from: &[usize]| {
        let mut v: Vec<usize> = from
            .iter()
            .flat_map(|&j| [j.wrapping_sub(w), j.wrapping_sub(1), j + 1, j + w])
            .filter(|&i| {
                let (x, y) = (i % w, i / w);
                x > 0 && x + 1 < w && y > 0 && y + 1 < h && marks.clean(i)
            })
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    // A clean pixel beside dust is dust too if it is dark against the clean pixels around it.
    // The pass marks only GROWN, so which pixels are beside dust is known before it starts.
    let mut grown = Vec::new();
    for i in beside(&marks, &marks.at) {
        let (x, y) = (i % w, i / w);
        let (mut n, mut s, mut q) = (0usize, 0f64, 0f64);
        for yy in y.saturating_sub(r)..(y + r + 1).min(h) {
            for xx in x.saturating_sub(r)..(x + r + 1).min(w) {
                if marks.clean(yy * w + xx) {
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
                marks.mark(i);
                grown.push(i);
            }
        }
    }
    // Fill in: three or four marked 4-neighbors. The neighbors below and to the right are not
    // visited yet, so a pixel the pass marks had a marked neighbor before it started.
    let mut near = beside(&marks, &marks.at);
    near.extend(beside(&marks, &grown));
    near.sort_unstable();
    near.dedup();
    for i in near {
        if [i - w, i + w, i - 1, i + 1]
            .into_iter()
            .filter(|&j| !marks.clean(j))
            .count()
            > 2
        {
            marks.mark(i);
            grown.push(i);
        }
    }
    if grown.is_empty() {
        return marks;
    }
    let Marks { bits, at, .. } = marks;
    let mut all: Vec<(usize, u8)> = at.into_iter().map(|i| (i, state::DUST)).collect();
    all.extend(grown.into_iter().map(|i| (i, state::GROWN)));
    all.sort_unstable_by_key(|&(i, _)| i);
    let (at, states) = all.into_iter().unzip();
    Marks {
        width: w,
        height: h,
        bits,
        at,
        states,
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
    px: impl Fn(usize) -> [u16; 3],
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
        let px = px(j).map(u32::from);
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

/// The image being repaired, in the working scale: the linear scan with the pixels filled so far.
trait Work {
    fn get(&self, i: usize) -> [u16; 3];
    fn done(&self, i: usize) -> bool;
    /// Fills marked pixel `i`.
    fn set(&mut self, i: usize, px: [u16; 3]);
}

/// A full-size working copy.
struct Dense {
    buf: Vec<u16>,
    done: Vec<bool>,
}

impl Work for Dense {
    fn get(&self, i: usize) -> [u16; 3] {
        [self.buf[i * 3], self.buf[i * 3 + 1], self.buf[i * 3 + 2]]
    }

    fn done(&self, i: usize) -> bool {
        self.done[i]
    }

    fn set(&mut self, i: usize, px: [u16; 3]) {
        self.buf[i * 3..i * 3 + 3].copy_from_slice(&px);
        self.done[i] = true;
    }
}

/// The scan read through [`to_work`], and the values of the marked pixels filled so far.
struct Sparse<'a> {
    linear: &'a Image,
    marks: &'a Marks,
    /// Where each row's marked pixels start in `marks.at`, and the end.
    rows: &'a [usize],
    /// The group of marks filled, by number: each slot's group and its place in that group.
    /// Marks of other groups read as the scan.
    group: (u32, &'a [u32], &'a [u32]),
    /// Each of the group's values once filled.
    px: Vec<Option<[u16; 3]>>,
}

impl Sparse<'_> {
    /// Where pixel `i` is in the group, None when it is clean or of another group.
    fn local(&self, i: usize) -> Option<usize> {
        if self.marks.clean(i) {
            return None;
        }
        let y = i / self.linear.width;
        let (a, b) = (self.rows[y], self.rows[y + 1]);
        let k = a + self.marks.at[a..b]
            .binary_search(&i)
            .expect("a marked pixel is in marks.at");
        let (g, owner, local) = self.group;
        (owner[k] == g).then(|| local[k] as usize)
    }

    /// The fill of pixel `i`, None when it is clean or not filled yet.
    fn filled(&self, i: usize) -> Option<[u16; 3]> {
        self.local(i).and_then(|l| self.px[l])
    }
}

impl Work for Sparse<'_> {
    fn get(&self, i: usize) -> [u16; 3] {
        self.filled(i).unwrap_or_else(|| {
            let d = &self.linear.data[i * 3..i * 3 + 3];
            [d[0], d[1], d[2]].map(to_work)
        })
    }

    fn done(&self, i: usize) -> bool {
        self.filled(i).is_some()
    }

    fn set(&mut self, i: usize, px: [u16; 3]) {
        let l = self.local(i).expect("only the slots filled are set");
        self.px[l] = Some(px);
    }
}

/// `CFilmRepairDust2::Repair` of the marked pixels at `slots` (in `marks.at`, in raster order).
/// Each pass visits them in raster order, on one core: a fill reads pixels filled before it.
/// A fill reads no farther than [`fill_cache::REACH`] from its marks, so marks farther apart
/// than that fill alike whether they are repaired together or apart.
fn repair(work: &mut impl Work, marks: &Marks, slots: &[usize], limit: usize) {
    let (w, h) = (marks.width, marks.height);
    if slots.is_empty() {
        return;
    }
    let at = |k: usize| marks.at[k];

    // Pass 1: specks and the edges of larger marks, from their clean neighbors.
    let mut left = false;
    for &k in slots {
        let (i, s) = (at(k), marks.states[k]);
        let (x, y) = (i % w, i / w);
        match s {
            state::DUST | state::GROWN | 1 => {
                match two_brightest(|j| work.get(j), x, y, w, h, |j| marks.clean(j)) {
                    Some(px) => work.set(i, px),
                    None => left = true,
                }
            }
            _ => left = true,
        }
    }

    // Pass 2: interpolate across the shorter run of marked pixels, adding grain.
    let mut stuck = false;
    if left {
        for &k in slots {
            let i = at(k);
            let (x, y) = (i % w, i / w);
            if work.done(i) {
                continue;
            }
            let clean = |xx: usize, yy: usize| marks.clean(yy * w + xx);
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
            let rgb = |xx: usize, yy: usize| work.get(yy * w + xx).map(f64::from);
            let (c0, c1) = (rgb(xs, ys), rgb(xe, ye));
            let len = if ys > 8 { 8 } else { ys.saturating_sub(1) };
            let texture = (len > 1).then(|| rgb_texture(&*work, w, xs, ys, len));
            let (dx, dy) = (usize::from(xs < xe), usize::from(ys < ye));
            let (mut px, mut py) = (xs + dx, ys + dy);
            let mut step = 1;
            while (px, py) != (xe, ye) {
                let j = py * w + px;
                if !work.done(j) {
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
                    work.set(j, v);
                }
                step += 1;
                px += dx;
                py += dy;
            }
        }
    }

    // Pass 3: what neither pass reached, from clean or repaired neighbors.
    for _ in 0..4 {
        if !stuck {
            break;
        }
        stuck = false;
        for &k in slots {
            let i = at(k);
            let (x, y) = (i % w, i / w);
            if work.done(i) {
                continue;
            }
            let usable = |j: usize| marks.clean(j) || work.done(j);
            match two_brightest(|j| work.get(j), x, y, w, h, usable) {
                Some(px) => work.set(i, px),
                None => stuck = true,
            }
        }
    }
}

/// `GetRGBTexture`: the grain of column `x` above row `y`, `len` rows up, each sample minus the
/// mean of it and its vertical neighbors (integer division, as FlexColor).
fn rgb_texture(work: &impl Work, w: usize, x: usize, y: usize, len: usize) -> Vec<[f64; 3]> {
    let at = |yy: usize| work.get(yy * w + x).map(i64::from);
    (0..len)
        .map(|i| {
            let row = y - 1 - i;
            let (up, mid, down) = (at(row - 1), at(row), at(row + 1));
            [0, 1, 2].map(|c| (mid[c] - (up[c] + mid[c] + down[c]) / 3) as f64)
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

/// `GrainFilterAndLookup`, in place: a vertical median of three rows, then a horizontal median
/// of three of those, with the coherence rule of [`median3_rgb`]. The first and last row pass
/// unchanged; the first and last pixel of a row get the vertical median only. Each row reads the
/// rows around it as they were before the filter.
fn grain_filter(buf: &mut [u16], w: usize, h: usize) {
    if h < 3 || w < 1 {
        return;
    }
    let line = w * 3;
    let rows = band_rows(w, h).max(1);
    // The rows just outside each band, before any band changes them.
    let row = |y: usize| buf[y * line..(y + 1) * line].to_vec();
    let edges: Vec<(Vec<u16>, Vec<u16>)> = (0..h)
        .step_by(rows)
        .map(|y0| {
            let y1 = (y0 + rows).min(h);
            let above = y0.checked_sub(1).map(row).unwrap_or_default();
            let below = if y1 < h { row(y1) } else { Vec::new() };
            (above, below)
        })
        .collect();
    par_rows(buf, line, rows, |y0, band| {
        let (above, below) = &edges[y0 / rows];
        let n = band.len() / line;
        // Rows y - 1 and y as they were.
        let mut prev = above.clone();
        let mut cur = band[..line].to_vec();
        let mut vert = vec![[0u16; 3]; w];
        let mut out = vec![0u16; line];
        for r in 0..n {
            let y = y0 + r;
            let next = if r + 1 < n {
                &band[(r + 1) * line..(r + 2) * line]
            } else {
                below.as_slice()
            };
            if y > 0 && y + 1 < h {
                let px = |row: &[u16], x: usize| [row[x * 3], row[x * 3 + 1], row[x * 3 + 2]];
                for (x, v) in vert.iter_mut().enumerate() {
                    *v = median3_rgb(px(&prev, x), px(&cur, x), px(next, x));
                }
                for (x, o) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                    *o = if x == 0 || x + 1 == w {
                        vert[x]
                    } else {
                        median3_rgb(vert[x - 1], vert[x], vert[x + 1])
                    };
                }
            }
            std::mem::swap(&mut prev, &mut cur);
            cur.clear();
            cur.extend_from_slice(next);
            if y > 0 && y + 1 < h {
                band[r * line..(r + 1) * line].copy_from_slice(&out);
            }
        }
    });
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
            fill: Fill::FlexColor,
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
                fill: Fill::FlexColor,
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
                fill: Fill::FlexColor,
            },
            Params {
                level: 0.5,
                dpi: 150.0,
                grain: false,
                fill: Fill::FlexColor,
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
            fill: Fill::FlexColor,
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

    /// The grain filter writing a copy, as a reference: a vertical median of three rows, then a horizontal median of three of
    /// those, with the coherence rule of [`median3_rgb`]. The first and last row pass unchanged; the
    /// first and last pixel of a row get the vertical median only.
    fn grain_filter_copy(buf: &[u16], w: usize, h: usize) -> Vec<u16> {
        let mut out = buf.to_vec();
        if h < 3 || w < 1 {
            return out;
        }
        let px = |x: usize, y: usize| -> [u16; 3] {
            let i = (y * w + x) * 3;
            [buf[i], buf[i + 1], buf[i + 2]]
        };
        par_rows(&mut out, w * 3, band_rows(w, h), |y0, band| {
            let mut vert = vec![[0u16; 3]; w];
            for (y, row) in (y0..).zip(band.chunks_exact_mut(w * 3)) {
                if y == 0 || y == h - 1 {
                    continue;
                }
                for (x, v) in vert.iter_mut().enumerate() {
                    *v = median3_rgb(px(x, y - 1), px(x, y), px(x, y + 1));
                }
                for (x, o) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                    *o = if x == 0 || x + 1 == w {
                        vert[x]
                    } else {
                        median3_rgb(vert[x - 1], vert[x], vert[x + 1])
                    };
                }
            }
        });
        out
    }

    /// The grain filter in place equals the filter writing a copy, wherever bands start.
    #[test]
    fn grain_filter_in_place_equals_a_copy() {
        for (w, h) in [(1, 3), (2, 2), (5, 3), (31, 40), (64, 17)] {
            let img = grainy(w, h, 5);
            let want = grain_filter_copy(&img.data, w, h);
            for rows in [1, 2, 3, 7, 64] {
                crate::pipeline::TEST_BAND_ROWS.set(Some(rows));
                let mut got = img.data.clone();
                grain_filter(&mut got, w, h);
                crate::pipeline::TEST_BAND_ROWS.set(None);
                assert!(got == want, "{w}x{h} rows {rows}");
            }
        }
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
                fill: Fill::FlexColor,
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
                fill: Fill::FlexColor,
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

    /// A grainy scan with specks, a blot and faint lines across it, so the growth passes and
    /// every repair pass take part.
    pub(crate) fn dusty(w: usize, h: usize, seed: u64) -> Image {
        let mut img = grainy(w, h, seed);
        if w < 12 || h < 12 {
            return img;
        }
        let specks: Vec<_> = (0..(w * h / 150).max(1))
            .map(|k| (4 + (k * 37) % (w - 8), 4 + (k * 53) % (h - 8), 1 + k % 3))
            .collect();
        add_specks(&mut img, &specks);
        let mut darken = |x: usize, y: usize, by: u16| {
            let i = (y * w + x) * 3;
            img.data[i..i + 3].iter_mut().for_each(|v| *v = *v * 5 / by);
        };
        for y in h / 3..(h / 3 + 9).min(h) {
            for x in 5..(17).min(w - 5) {
                darken(x, y, 20);
            }
        }
        for y in 2..h - 2 {
            darken(w / 2, y, 6);
        }
        for x in 1..w - 1 {
            darken(x, h / 2, 15);
        }
        img
    }

    /// Images, resolutions and levels for the split tests: tiny ones (smaller than a band, or
    /// than the detection window) and dusty ones.
    pub(crate) fn split_cases() -> Vec<(Image, f64, f64)> {
        let mut v = Vec::new();
        for (w, h) in [(1, 1), (3, 2), (2, 40), (9, 8), (16, 15)] {
            v.push((grainy(w, h, 3), 3200.0, 0.5));
        }
        for (k, (w, h)) in [(61, 47), (40, 97), (97, 64)].into_iter().enumerate() {
            let img = dusty(w, h, k as u64 + 1);
            v.push((img.clone(), 3200.0, 0.5));
            v.push((img.clone(), 2400.0, 0.95));
            v.push((img, 1200.0, 0.3));
        }
        // Long enough for the Auto detector's scratches.
        v.push((dusty(60, 160, 4), 1200.0, 0.6));
        v
    }

    /// Bands put anywhere give the repair of one band on the calling thread, with either
    /// detector and Auto with either fill, with and without the grain filter.
    #[test]
    fn repair_is_the_same_on_any_split() {
        use crate::pipeline::{TEST_BAND_ROWS, tests::band_splits};
        for (img, dpi, level) in split_cases() {
            let h = img.height;
            for grain in [false, true] {
                let p = Params {
                    level,
                    dpi,
                    grain,
                    fill: Fill::FlexColor,
                };
                let tx = Params {
                    fill: Fill::Texture,
                    ..p
                };
                let run = |rows: usize| {
                    TEST_BAND_ROWS.set(Some(rows));
                    let auto = crate::dust::detect(&img, dpi, level);
                    let out = (
                        apply(&img, &p, None),
                        apply(&img, &p, Some(auto.clone())),
                        apply(&img, &tx, Some(auto)),
                    );
                    TEST_BAND_ROWS.set(None);
                    out
                };
                let one = run(h + 7);
                for rows in band_splits(h) {
                    assert!(run(rows) == one, "{}x{h} {p:?} rows {rows}", img.width);
                }
            }
        }
    }

    /// A mask of 40 x 3 px blots one clean row apart, down rows `y0..y1`: the run across each
    /// blot takes its grain from the column above, which is the blot above, already repaired.
    /// Marks hold a mask exactly, and changes to them land as on the mask, later ones winning.
    #[test]
    fn marks_hold_a_mask() {
        let (w, h) = (37, 23);
        let mut rng = Rng::new(9);
        let mut mask = Mask::new(w, h);
        let mut states = [state::DUST, state::GROWN, state::SCRATCH, state::BRUSH]
            .iter()
            .cycle();
        for v in &mut mask.data {
            if rng.next() < 0.2 {
                *v = *states.next().unwrap();
            }
        }
        let mut marks = Marks::of(&mask);
        assert_eq!(marks.to_mask(), mask);
        assert_eq!(marks.marked(), mask.marked());
        for (i, &v) in mask.data.iter().enumerate() {
            assert_eq!(marks.clean(i), v == state::CLEAN, "{i}");
        }
        let mut changes = Vec::new();
        for _ in 0..300 {
            let i = (rng.next() * (w * h) as f64) as usize;
            let s = if rng.next() < 0.5 {
                state::CLEAN
            } else {
                state::BRUSH
            };
            changes.push((i, s));
            mask.data[i] = s;
        }
        marks.set(changes);
        assert_eq!(marks, Marks::of(&mask));
    }

    fn blot_ladder(w: usize, h: usize, y0: usize, y1: usize) -> Mask {
        let mut mask = Mask::new(w, h);
        for y in (y0..y1).filter(|y| (y - y0) % 4 != 3) {
            mask.data[y * w + 10..y * w + 50].fill(state::DUST);
        }
        mask
    }

    /// Two dark scratches one bright column apart, joined at the top: the fill-in pass closes
    /// the gap row by row from the join down.
    pub(crate) fn twin_scratches(w: usize, h: usize) -> Image {
        let mut img = grainy(w, h, 9);
        for y in 4..h - 4 {
            for (x, num, den) in [
                (30, 1, 6),
                (31, if y == 4 { 1 } else { 5 }, if y == 4 { 6 } else { 4 }),
                (32, 1, 6),
            ] {
                let i = (y * w + x) * 3;
                for v in &mut img.data[i..i + 3] {
                    *v = (u32::from(*v) * num / den).min(16383) as u16;
                }
            }
        }
        img
    }

    /// Why a banded export cannot repair each band on its own: a band repaired with three times
    /// the context rows the stage's windows and searches span still differs from the whole
    /// image, in the growth passes (twin scratches) and in the repair (a ladder of blots).
    #[test]
    fn marks_reach_past_any_fixed_context() {
        let (w, h) = (80, 420);
        let p = Params {
            level: 0.6,
            dpi: 2400.0,
            grain: false,
            fill: Fill::FlexColor,
        };
        let r = radius(p.dpi);
        let context = 3 * (r + 3 + run_limit(r) + 14);
        let (y0, y1) = (context + 30, context + 60);
        let differs = |img: &Image, mask: Option<Mask>| {
            let (whole, _) = apply(img, &p, mask.clone());
            let c0 = y0 - context;
            let rows = Image {
                width: w,
                height: y1 - c0,
                data: img.data[c0 * w * 3..y1 * w * 3].to_vec(),
            };
            let (band, _) = apply(&rows, &p, mask.map(|m| m.rows(c0, y1)));
            band.data[(y0 - c0) * w * 3..] != whole.data[y0 * w * 3..y1 * w * 3]
        };
        assert!(differs(&twin_scratches(w, h), None));
        assert!(differs(&grainy(w, h, 3), Some(blot_ladder(w, h, 4, h - 4))));
    }

    /// A patch found on the whole image and applied band by band, with [`Params::margin`] rows
    /// of context, gives the whole image's repair.
    #[test]
    fn a_patch_applies_band_by_band() {
        let mut cases: Vec<(Image, Option<Mask>, f64, f64)> = split_cases()
            .into_iter()
            .map(|(img, dpi, level)| (img, None, dpi, level))
            .collect();
        cases.push((twin_scratches(80, 300), None, 2400.0, 0.6));
        cases.push((
            grainy(80, 300, 3),
            Some(blot_ladder(80, 300, 4, 296)),
            2400.0,
            0.6,
        ));
        for (img, mask, dpi, level) in cases {
            let (w, h) = (img.width, img.height);
            for (grain, fill) in [false, true]
                .into_iter()
                .flat_map(|g| [(g, Fill::FlexColor), (g, Fill::Texture)])
            {
                let p = Params {
                    level,
                    dpi,
                    grain,
                    fill,
                };
                let (whole, _) = apply(&img, &p, mask.clone());
                let (patch, _) = Patch::find(&img, &p, mask.as_ref().map(Marks::of));
                for rows in [1, 7, 64] {
                    let mut banded = Vec::new();
                    for y0 in (0..h).step_by(rows) {
                        let y1 = (y0 + rows).min(h);
                        let (c0, c1) = (y0.saturating_sub(p.margin()), (y1 + p.margin()).min(h));
                        let ctx = Image {
                            width: w,
                            height: c1 - c0,
                            data: img.data[c0 * w * 3..c1 * w * 3].to_vec(),
                        };
                        let out = patch.apply(&ctx, c0, &p);
                        banded.extend_from_slice(&out.data[(y0 - c0) * w * 3..(y1 - c0) * w * 3]);
                    }
                    assert!(banded == whole.data, "{w}x{h} {p:?} rows {rows}");
                }
            }
        }
    }

    /// A patch applied to rects of the scan, each with [`Params::margin`] pixels of context on
    /// every side, gives the whole image's repair.
    #[test]
    fn a_patch_applies_rect_by_rect() {
        let (w, h) = (80, 300);
        let cases = [
            (twin_scratches(w, h), None),
            (grainy(w, h, 3), Some(blot_ladder(w, h, 4, h - 4))),
        ];
        for (img, mask) in cases {
            for (grain, fill) in [false, true]
                .into_iter()
                .flat_map(|g| [(g, Fill::FlexColor), (g, Fill::Texture)])
            {
                let p = Params {
                    level: 0.6,
                    dpi: 2400.0,
                    grain,
                    fill,
                };
                let (whole, _) = apply(&img, &p, mask.clone());
                let (patch, _) = Patch::find(&img, &p, mask.as_ref().map(Marks::of));
                for side in [1, 13, 64] {
                    for y0 in (0..h).step_by(side) {
                        for x0 in (0..w).step_by(side) {
                            let (x1, y1) = ((x0 + side).min(w), (y0 + side).min(h));
                            let m = p.margin();
                            let (cx, cy) = (x0.saturating_sub(m), y0.saturating_sub(m));
                            let (cx1, cy1) = ((x1 + m).min(w), (y1 + m).min(h));
                            let mut data = Vec::new();
                            for y in cy..cy1 {
                                data.extend_from_slice(&img.row(y)[cx * 3..cx1 * 3]);
                            }
                            let ctx = Image {
                                width: cx1 - cx,
                                height: cy1 - cy,
                                data,
                            };
                            let out = patch.apply_part(&ctx, (cx, cy), &p);
                            for y in y0..y1 {
                                let o = ((y - cy) * ctx.width + x0 - cx) * 3;
                                assert_eq!(
                                    out.data[o..o + (x1 - x0) * 3],
                                    whole.row(y)[x0 * 3..x1 * 3],
                                    "grain {grain} {fill:?} side {side} at ({x0}, {y})"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// FNV-1a over masks and images, little-endian.
    pub(crate) fn fnv(hash: u64, bytes: impl IntoIterator<Item = u8>) -> u64 {
        bytes.into_iter().fold(hash, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    }

    /// The split cases' repairs and masks, each detector and fill hashed apart, as the one-core pass on
    /// main (before #65) gave them, so running on every core changed no pixel. A deliberate
    /// change to the repair or a detector updates its hash.
    #[test]
    fn repair_matches_the_one_core_pass() {
        let mut hash = [0xcbf2_9ce4_8422_2325u64; 3];
        let mut states = [0; 10];
        for (img, dpi, level) in split_cases() {
            for grain in [false, true] {
                let p = Params {
                    level,
                    dpi,
                    grain,
                    fill: Fill::FlexColor,
                };
                let tx = Params {
                    fill: Fill::Texture,
                    ..p
                };
                let auto = crate::dust::detect(&img, dpi, level);
                for (k, (out, mask)) in [
                    apply(&img, &p, None),
                    apply(&img, &p, Some(auto.clone())),
                    apply(&img, &tx, Some(auto)),
                ]
                .into_iter()
                .enumerate()
                {
                    mask.data.iter().for_each(|&s| states[usize::from(s)] += 1);
                    hash[k] = fnv(hash[k], mask.data);
                    hash[k] = fnv(hash[k], out.data.iter().flat_map(|v| v.to_le_bytes()));
                }
            }
        }
        // Every state the repair handles takes part: dust, grown and scratches.
        assert!(states[usize::from(state::DUST)] > 1000, "{states:?}");
        assert!(states[usize::from(state::GROWN)] > 100, "{states:?}");
        assert!(states[usize::from(state::SCRATCH)] > 50, "{states:?}");
        // FlexColor's detector and repair (with both detectors' hashes together this was
        // 0x0be0_37bb_2f0e_e6b8 before Auto's candidate scoring).
        assert_eq!(hash[0], 0xe35d_7a1a_6cc6_e7da);
        // Auto's mask and the repair of it; candidate scoring (#127) changed it.
        assert_eq!(hash[1], 0xefb5_d094_13f4_7272);
        // Auto's mask and the texture fill Auto uses by default (#203).
        assert_eq!(hash[2], 0x669a_d7d2_086f_9d83, "{:#x}", hash[2]);
    }
}
