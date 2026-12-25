//! The grain-limited resolution of a scan: the lowest dpi that still holds the detail of the
//! picture, past which more pixels only show more of the film's grain
//! (docs/roadmap/grain-limited-dpi.md).
//!
//! The picture is cut into tiles, and each tile's power is measured per spatial frequency, in
//! density (the logarithm of the light), where grain is about equally strong in light and dark
//! parts. A plain part of the picture (sky, a wall) has only grain and scanner noise. A detailed
//! part with equally strong grain has the same noise and, up to some frequency, detail on top:
//! the frequency where the two spectra meet is where the detail ends.
//!
//! It is a practical limit, not a physical one: grain and detail overlap, and eyes can follow a
//! long line a little way below the grain. Camera shake, a soft lens and a scan out of focus end
//! the detail early too. The first two are what the number is for. The last one cannot be told
//! from the picture alone, so the user is asked for a sharp scan.
//!
//! The limits below were set on 20 real scans at 3200 dpi (Flextight 848; negatives, slides and
//! B&W), so that a scan resized to the answer and back loses no visible detail.

use std::f32::consts::PI;

use crate::crop::PixelCrop;
use crate::helpers::{median, percentile};
use crate::image::Image;
use crate::repair::{Mask, state};

/// Side of a measured tile, pixels.
const TILE: usize = 256;
/// Tiles measured at most; a large scan is sampled evenly.
const MAX_TILES: f64 = 900.0;
/// Rings of the spectrum (one cycle per tile each) averaged into one band.
const RINGS: usize = 4;
/// Bands from 0 to Nyquist (half a cycle per pixel).
const BANDS: usize = TILE / 2 / RINGS;
/// The first band compared: below it are the slow tones of the picture, not its detail.
const FIRST: usize = 1;
/// The top bands, which set how strong a tile's noise is.
const TOP: usize = BANDS * 27 / 32;
/// The bands the noise under a tile's detail is worked out from: the upper third.
const TAIL: usize = BANDS * 11 / 16;
/// Tiles are compared with plain ones at most this much lighter or darker (natural logarithm of
/// the light, 0.22 in density): grain and scanner noise mix differently at another density.
const SAME_DENSITY: f32 = 0.5;
/// ... and their own noise is at most this many times weaker or stronger. More is detail that
/// goes on to the limit of the scan.
const SAME_NOISE: f32 = 2.0;
/// Top bands at most this many times stronger than the plain tiles' are noise alone.
const NOISE_ALONE: f32 = 1.25;
/// Dust is left out as Auto dust removal finds it at this level. It can take a few small, dense
/// points of the picture (stars) for dust, which the many other tiles make up for.
const DUST_LEVEL: f64 = 0.5;
/// A tile whose noise is at least this share rounding to whole levels is too dark to judge.
const ROUNDED: f32 = 0.1;
/// Plain tiles taken for one comparison: a tenth of those there are, and at least this many...
const PLAIN: usize = 8;
/// ... if there are so many; fewer than this are not enough.
const MIN_PLAIN: usize = 4;
/// Grain is equally strong at all low frequencies, a picture is not: a plain tile has at most
/// this many times more power in the slowest rings than in the next.
const PLAIN_SLOPE: f32 = 4.0;
/// A tile has detail when its low bands are this many times stronger than a plain tile's.
const DETAILED: f32 = 4.0;
/// Tiles with detail needed for an answer.
const MIN_DETAILED: usize = 12;
/// Tiles that overlap by half share a missed speck of dust: this many never decide alone.
const SHARED: usize = 4;
/// Detail counts while its power is at least this share of the noise's.
const DETAIL_TO_NOISE: f32 = 0.35;
/// The share of the detailed tiles whose detail may end above the answer: the sharp subject
/// decides, not a soft background, but not one speck of dust either.
const QUANTILE: f32 = 0.9;
/// Pixels asked for beyond the two per cycle that hold a frequency in theory.
const MARGIN: f64 = 1.25;
/// Detail that needs this share of the scan's own dpi goes on to the limit of the scan: the
/// last bands cannot show its end.
const LIMIT: f64 = 0.9;
/// An answer is a multiple of this, dpi.
const STEP: f64 = 50.0;
/// The power of a picture's detail falls about with the square of the frequency, and faster past
/// what the lens held. Where less than this share is gone at [`FURTHER`] times the frequency, the
/// tile's grain is stronger than the plain tiles' (the holder's edge, or a part out of focus), and
/// the comparison tells nothing.
const STALL: f32 = 0.8;
const FURTHER: f32 = 1.4;

/// Why a scan gave no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unclear {
    /// The scan does not say its resolution.
    NoDpi,
    /// Too few pixels to compare parts of the picture.
    TooSmall,
    /// No part with fine detail that stands out from the grain.
    NoDetail,
    /// No plain part that shows the grain alone.
    NoPlainArea,
}

impl Unclear {
    /// In English, for `flexctl`.
    pub fn message(self) -> &'static str {
        match self {
            Unclear::NoDpi => "the file does not say its resolution",
            Unclear::TooSmall => "the scan is too small to measure",
            Unclear::NoDetail => "the scan has too little fine detail to measure",
            Unclear::NoPlainArea => {
                "the scan has no plain area, about as light as its detail, that shows the grain alone"
            }
        }
    }
}

/// Where the detail of a scan ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Finding {
    /// A scan at this dpi holds all the detail; at most the scan's own dpi.
    Enough(f64),
    /// The detail goes on to the limit of the scan: a higher dpi can possibly show more.
    Beyond,
    Unclear(Unclear),
}

/// One band of the measured spectrum.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    /// The dpi whose pixels just hold the band's middle frequency (two per cycle).
    pub dpi: f64,
    /// Power of the detail over the noise's; 0 when there is only noise.
    pub detail: f32,
    /// Power of the noise (the grain) over its own at low frequencies.
    pub noise: f32,
}

/// The measured resolution of a scan.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolve {
    /// The scan's own dpi.
    pub dpi: f64,
    pub finding: Finding,
    /// The dpi whose pixels just hold the frequency where the grain's power is down to half.
    /// None when it stays above half in the whole scan, or was not measured.
    pub grain_dpi: Option<f64>,
    /// Detail over noise from low to high frequencies, in the tiles that decided. Empty
    /// without an answer.
    pub bands: Vec<Band>,
    /// Tiles measured, and those with detail to judge.
    pub tiles: usize,
    pub detailed: usize,
}

/// A tile's spectrum.
struct Tile {
    bands: [f32; BANDS],
    /// Mean of the logarithm of the light.
    light: f32,
    /// Power of the low bands.
    texture: f32,
    /// Power of the slowest rings over the next ones.
    slope: f32,
}

/// Dpi whose Nyquist frequency is `f` cycles per pixel of a scan at `dpi`.
fn nyquist_dpi(f: f64, dpi: f64) -> f64 {
    2.0 * f * dpi
}

/// The middle of band `b` (fractions allowed), cycles per pixel.
fn frequency(b: f64) -> f64 {
    (b * RINGS as f64 + (RINGS - 1) as f64 / 2.0) / TILE as f64
}

fn mean(v: &[f32]) -> f32 {
    v.iter().sum::<f32>() / v.len().max(1) as f32
}

/// Measures `img`, scanned at `dpi`, or the part of it in `crop`, on the worker pool.
pub fn measure(img: &Image, dpi: f64, crop: Option<PixelCrop>) -> Resolve {
    let crop = crop.unwrap_or((0, 0, img.width, img.height));
    let tiles = if dpi > 0.0 {
        tiles(img, dpi, crop)
    } else {
        Vec::new()
    };
    let mut out = Resolve {
        dpi,
        finding: Finding::Unclear(Unclear::TooSmall),
        grain_dpi: None,
        bands: Vec::new(),
        tiles: tiles.len(),
        detailed: 0,
    };
    if dpi <= 0.0 {
        out.finding = Finding::Unclear(Unclear::NoDpi);
        return out;
    }
    if tiles.len() < MIN_DETAILED + MIN_PLAIN {
        // A large scan has tiles, only too dark ones.
        let (_, _, w, h) = crop;
        if w * h >= 32 * TILE * TILE && w.min(h) >= TILE {
            out.finding = Finding::Unclear(Unclear::NoDetail);
        }
        return out;
    }
    // By density, so the tiles as light as one are next to it.
    let mut order: Vec<&Tile> = tiles.iter().collect();
    order.sort_by(|a, b| a.light.total_cmp(&b.light));
    let judged = flexdrum_pool::map(0..order.len(), |i| {
        let t = order[i];
        let lo = order.partition_point(|o| o.light < t.light - SAME_DENSITY);
        let hi = order.partition_point(|o| o.light <= t.light + SAME_DENSITY);
        compare(t, &order[lo..hi])
    });
    let mut found: Vec<Box<Compared>> = Vec::new();
    let (mut plain, mut no_plain) = (0, 0);
    for c in judged {
        match c {
            Judged::Detail(c) => found.push(c),
            Judged::NoPlain => no_plain += 1,
            Judged::Plain => plain += 1,
        }
    }
    out.detailed = found.len();
    if found.len() < MIN_DETAILED {
        out.finding = Finding::Unclear(if no_plain > found.len() + plain {
            Unclear::NoPlainArea
        } else {
            Unclear::NoDetail
        });
        return out;
    }
    let mut ends: Vec<f32> = found.iter().map(|c| c.end).collect();
    let q = QUANTILE.min(1.0 - (SHARED + 1) as f32 / ends.len() as f32);
    let end = percentile(&mut ends, q).unwrap_or(0.0);
    let half = percentile(&mut ends, q - 0.2).unwrap_or(0.0);
    // The tiles around the answer show what it rests on.
    let deciding: Vec<&Compared> = found
        .iter()
        .map(Box::as_ref)
        .filter(|c| c.end >= half)
        .collect();
    let mid = |f: &dyn Fn(&Compared) -> f32| {
        median(&mut deciding.iter().map(|c| f(c)).collect::<Vec<_>>()).unwrap_or(0.0)
    };
    let noise: Vec<f32> = (0..BANDS)
        .map(|b| mid(&|c| c.noise[b] / c.noise_level()))
        .collect();
    out.bands = (FIRST..BANDS)
        .map(|b| Band {
            dpi: nyquist_dpi(frequency(b as f64), dpi),
            detail: mid(&|c| c.detail[b]),
            noise: noise[b],
        })
        .collect();
    out.grain_dpi = (FIRST..BANDS).find(|&b| noise[b] < 0.5).map(|b| {
        let end = crossing(b, noise[b - 1], noise[b], 0.5);
        nyquist_dpi(frequency(f64::from(end)), dpi)
    });
    let held = nyquist_dpi(frequency(f64::from(end)), dpi);
    if held >= dpi * LIMIT {
        out.finding = Finding::Beyond;
        return out;
    }
    // No finer than the method can tell. The margin never asks for more than this scan, which
    // shows the end of the detail.
    let enough = ((held * MARGIN / STEP).ceil() * STEP).min(dpi);
    out.finding = Finding::Enough(enough);
    out
}

/// A tile with detail, against plain ones.
struct Compared {
    /// The band where the detail ends.
    end: f32,
    detail: [f32; BANDS],
    noise: [f32; BANDS],
}

impl Compared {
    /// The noise's power where nothing has worn it down yet.
    fn noise_level(&self) -> f32 {
        let low = |b: usize| mean(&self.noise[b..b + 3]);
        low(FIRST).max(low(FIRST + 3))
    }
}

enum Judged {
    Detail(Box<Compared>),
    /// Only grain, or too little more to judge.
    Plain,
    /// It has nothing to be compared with.
    NoPlain,
}

/// Compares `t` with the plainest of `like`, the tiles about as light as it.
fn compare(t: &Tile, like: &[&Tile]) -> Judged {
    let mut plain: Vec<&Tile> = like
        .iter()
        .copied()
        .filter(|o| o.slope < PLAIN_SLOPE)
        .collect();
    if plain.len() < MIN_PLAIN {
        return Judged::NoPlain;
    }
    plain.sort_by(|a, b| a.texture.total_cmp(&b.texture));
    plain.truncate(PLAIN.max(plain.len() / 10));
    if t.texture < DETAILED * plain[plain.len() / 2].texture {
        return Judged::Plain;
    }
    let noise: [f32; BANDS] = std::array::from_fn(|b| {
        median(&mut plain.iter().map(|o| o.bands[b]).collect::<Vec<_>>()).unwrap_or(1.0)
    });
    let ratio: [f32; BANDS] = std::array::from_fn(|b| t.bands[b] / noise[b].max(1e-9));
    if flat(&ratio) {
        return Judged::NoPlain;
    }
    let floor = noise_under(&ratio).clamp(1.0 / SAME_NOISE, SAME_NOISE);
    let detail = ratio.map(|r| (r / floor - 1.0).max(0.0));
    if stalls(&detail) {
        return Judged::NoPlain;
    }
    // The first band where the detail drowns, and stays so in the next: one band alone can be
    // a gap in the picture's own pattern.
    let below = |b: usize| detail[b] < DETAIL_TO_NOISE;
    let Some(b) = (FIRST..BANDS).find(|&b| below(b) && (b + 1 == BANDS || below(b + 1))) else {
        return Judged::Detail(Box::new(Compared {
            end: (BANDS - 1) as f32,
            detail,
            noise,
        }));
    };
    if b <= FIRST {
        return Judged::Plain;
    }
    Judged::Detail(Box::new(Compared {
        end: crossing(b, detail[b - 1], detail[b].max(0.05), DETAIL_TO_NOISE),
        detail,
        noise,
    }))
}

/// Whether the detail stops falling while it still counts. Much stronger detail is left alone: a
/// pattern in the picture, such as the weave of a fabric, can have a bump there. The lowest bands
/// average few rings and are left out too.
fn stalls(detail: &[f32; BANDS]) -> bool {
    let at = |b: usize| detail.get(b..b + 3).map(mean);
    (2 * FIRST + 2..BANDS).any(|b| {
        let further = (b as f32 * FURTHER).round() as usize;
        let (Some(here), Some(there)) = (at(b), at(further)) else {
            return false;
        };
        here < DETAILED && there > DETAIL_TO_NOISE && there > here * STALL
    })
}

/// Whether a tile is about equally stronger than the plain ones at all frequencies: stronger
/// grain (the plain tiles are clear film, for example), and no detail.
fn flat(ratio: &[f32; BANDS]) -> bool {
    mean(&ratio[FIRST..FIRST + 3]) < DETAILED * mean(&ratio[TOP..])
}

/// Where power falls through `level` between band `b - 1` (at `over`) and band `b` (at
/// `under`): it falls by a share per band, so evenly on a logarithmic scale.
fn crossing(b: usize, over: f32, under: f32, level: f32) -> f32 {
    let part = (over / level).ln() / (over / under).ln().max(1e-6);
    (b - 1) as f32 + part.clamp(0.0, 1.0)
}

/// The level a tile's spectrum over a plain one's settles at: the tile's own noise. The detail
/// possibly still falls toward it in the top bands, so it is the constant part of a fit of
/// `noise + detail / f^3` to them.
fn noise_under(ratio: &[f32; BANDS]) -> f32 {
    let top = mean(&ratio[TOP..]);
    if top < NOISE_ALONE {
        return top;
    }
    let n = (BANDS - TAIL) as f32;
    let x = |b: usize| (BANDS as f32 / (b as f32 + 0.5)).powi(3);
    let mx = (TAIL..BANDS).map(x).sum::<f32>() / n;
    let my = mean(&ratio[TAIL..]);
    let (mut xy, mut xx) = (0.0, 0.0);
    for (b, r) in ratio.iter().enumerate().skip(TAIL) {
        xy += (x(b) - mx) * (r - my);
        xx += (x(b) - mx).powi(2);
    }
    let slope = (xy / xx).max(0.0);
    my - slope * mx
}

/// The spectra of tiles spread evenly over the crop of `img`.
fn tiles(img: &Image, dpi: f64, (left, top, width, height): PixelCrop) -> Vec<Tile> {
    if width < TILE || height < TILE {
        return Vec::new();
    }
    let area = (width * height) as f64;
    let step = ((area / MAX_TILES).sqrt().ceil() as usize).max(TILE / 2);
    let at: Vec<(usize, usize)> = (top..=top + height - TILE)
        .step_by(step)
        .flat_map(|y| {
            (left..=left + width - TILE)
                .step_by(step)
                .map(move |x| (x, y))
        })
        .collect();
    let dust = crate::dust::detect(img, dpi, DUST_LEVEL);
    let fft = Fft::new(TILE);
    let window: Vec<f32> = (0..TILE)
        .map(|i| 0.5 - 0.5 * (2.0 * PI * (i as f32 + 0.5) / TILE as f32).cos())
        .collect();
    let per = at.len().div_ceil(flexdrum_pool::threads() * 4).max(1);
    flexdrum_pool::map(at.chunks(per), |chunk| {
        let mut buf = vec![[0f32; 2]; TILE * TILE];
        chunk
            .iter()
            .filter_map(|&(x, y)| tile(img, &dust, x, y, &window, &fft, &mut buf))
            .collect::<Vec<_>>()
    })
    .into_iter()
    .flatten()
    .collect()
}

/// The spectrum of the tile at `(x0, y0)`; None where the scan has only rounding noise (very
/// dark parts, or one flat value).
fn tile(
    img: &Image,
    dust: &Mask,
    x0: usize,
    y0: usize,
    window: &[f32],
    fft: &Fft,
    buf: &mut [[f32; 2]],
) -> Option<Tile> {
    // The variance of rounding, in density.
    let mut rounding = 0f64;
    let mut marked = vec![false; TILE * TILE];
    for (y, row) in buf.as_chunks_mut::<TILE>().0.iter_mut().enumerate() {
        let from = ((y0 + y) * img.width + x0) * 3;
        // Green: the channel with most of the picture's detail, and the only one in B&W.
        for (px, p) in row.iter_mut().zip(img.data[from..].as_chunks::<3>().0) {
            let v = f32::from(p[1].max(1));
            *px = [v.ln(), 0.0];
            rounding += f64::from(1.0 / (12.0 * v * v));
        }
        let from = (y0 + y) * dust.width + x0;
        for (m, d) in marked[y * TILE..]
            .iter_mut()
            .zip(&dust.data[from..from + TILE])
        {
            *m = *d != state::CLEAN;
        }
    }
    fill(buf, &marked);
    let light = buf.iter().map(|p| p[0]).sum::<f32>() / buf.len() as f32;
    flatten(buf);
    for (y, row) in buf.as_chunks_mut::<TILE>().0.iter_mut().enumerate() {
        for (px, w) in row.iter_mut().zip(window) {
            px[0] *= w * window[y];
        }
    }
    fft.forward_2d(buf);
    let mut rings = [(0f64, 0u32); TILE / 2];
    for v in 0..TILE {
        let fy = v.min(TILE - v) as f32;
        // The input is real, so the other half mirrors this one.
        for u in 0..=TILE / 2 {
            let r = (fy * fy + (u * u) as f32).sqrt().round() as usize;
            if r < TILE / 2 {
                let [re, im] = buf[v * TILE + u];
                rings[r].0 += f64::from(re * re + im * im);
                rings[r].1 += 1;
            }
        }
    }
    let ring = |lo: usize, hi: usize| {
        let (p, n) = rings[lo..hi]
            .iter()
            .fold((0.0, 0), |(p, n), r| (p + r.0, n + r.1));
        (p / f64::from(n.max(1))) as f32
    };
    let bands: [f32; BANDS] = std::array::from_fn(|b| ring(b * RINGS, (b + 1) * RINGS));
    let top = mean(&bands[TOP..]);
    let through = window.iter().map(|w| w * w).sum::<f32>().powi(2);
    let rounding = (rounding / (TILE * TILE) as f64) as f32 * through;
    (rounding < top * ROUNDED).then(|| Tile {
        bands,
        light,
        texture: ring(RINGS, 4 * RINGS),
        slope: ring(2, 5) / ring(8, 15).max(f32::MIN_POSITIVE),
    })
}

/// Draws an even line over each marked pixel, between the clean ones on both sides of it, across
/// the mark where it is narrowest: dust has hard edges, which would count as fine detail.
fn fill(buf: &mut [[f32; 2]], marked: &[bool]) {
    // The clean pixels before and after place `i` of the line from `from`, by `step`.
    let ends = |from: usize, step: usize, i: usize| {
        let clean = |k: &usize| !marked[from + k * step];
        ((0..i).rev().find(clean), (i + 1..TILE).find(clean))
    };
    for at in (0..buf.len()).filter(|&at| marked[at]) {
        let (x, y) = (at % TILE, at / TILE);
        // A mark that goes on past the tile's edge is as wide as the tile.
        let line = [(at - x, 1, x), (x, TILE, y)]
            .into_iter()
            .map(|(from, step, i)| (from, step, i, ends(from, step, i)))
            .min_by_key(|(_, _, _, e)| match e {
                (Some(a), Some(b)) => b - a,
                (None, None) => usize::MAX,
                _ => TILE,
            });
        let Some((from, step, i, (before, after))) = line else {
            continue;
        };
        // Only clean pixels are read, so the order of the marked ones does not matter.
        let v = |k: usize| buf[from + k * step][0];
        buf[at][0] = match (before, after) {
            (Some(a), Some(b)) => v(a) + (v(b) - v(a)) * (i - a) as f32 / (b - a) as f32,
            (Some(k), None) | (None, Some(k)) => v(k),
            (None, None) => continue,
        };
    }
}

/// Takes the mean and an even slope out of a tile: light falloff is not detail.
fn flatten(buf: &mut [[f32; 2]]) {
    let mid = (TILE - 1) as f32 / 2.0;
    let (mut sum, mut sx, mut sy) = (0f64, 0f64, 0f64);
    for (y, row) in buf.as_chunks::<TILE>().0.iter().enumerate() {
        for (x, p) in row.iter().enumerate() {
            sum += f64::from(p[0]);
            sx += f64::from(p[0] * (x as f32 - mid));
            sy += f64::from(p[0] * (y as f32 - mid));
        }
    }
    let n = (TILE * TILE) as f64;
    // The sum of (x - mid)^2 over the tile.
    let spread = n * ((TILE * TILE - 1) as f64) / 12.0;
    let (m, gx, gy) = ((sum / n) as f32, (sx / spread) as f32, (sy / spread) as f32);
    for (y, row) in buf.as_chunks_mut::<TILE>().0.iter_mut().enumerate() {
        for (x, p) in row.iter_mut().enumerate() {
            p[0] -= m + gx * (x as f32 - mid) + gy * (y as f32 - mid);
        }
    }
}

/// A radix-2 Fourier transform of `n` complex values (`[re, im]`), a power of two.
struct Fft {
    n: usize,
    twiddles: Vec<[f32; 2]>,
}

impl Fft {
    fn new(n: usize) -> Fft {
        assert!(n.is_power_of_two() && n > 1);
        let twiddles = (0..n / 2)
            .map(|i| {
                let a = -2.0 * std::f64::consts::PI * i as f64 / n as f64;
                [a.cos() as f32, a.sin() as f32]
            })
            .collect();
        Fft { n, twiddles }
    }

    fn forward(&self, v: &mut [[f32; 2]]) {
        let shift = usize::BITS - self.n.trailing_zeros();
        for i in 0..self.n {
            let j = i.reverse_bits() >> shift;
            if i < j {
                v.swap(i, j);
            }
        }
        let mut half = 1;
        while half < self.n {
            let stride = self.n / 2 / half;
            for pair in v.chunks_exact_mut(2 * half) {
                let (a, b) = pair.split_at_mut(half);
                for (k, (a, b)) in a.iter_mut().zip(b).enumerate() {
                    let [c, s] = self.twiddles[k * stride];
                    let t = [b[0] * c - b[1] * s, b[0] * s + b[1] * c];
                    *b = [a[0] - t[0], a[1] - t[1]];
                    *a = [a[0] + t[0], a[1] + t[1]];
                }
            }
            half *= 2;
        }
    }

    /// The transform of an `n` x `n` square: the rows, then the columns.
    fn forward_2d(&self, v: &mut [[f32; 2]]) {
        let n = self.n;
        for row in v.chunks_exact_mut(n) {
            self.forward(row);
        }
        let mut column = vec![[0f32; 2]; n];
        for x in 0..n {
            for (y, c) in column.iter_mut().enumerate() {
                *c = v[y * n + x];
            }
            self.forward(&mut column);
            for (y, c) in column.iter().enumerate() {
                v[y * n + x] = *c;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDE: usize = 2048;

    /// Deterministic noise with a mean of 0 and a spread of 1.
    struct Noise(u64);

    impl Noise {
        fn next(&mut self) -> f32 {
            let mut unit = || {
                self.0 = self
                    .0
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ((self.0 >> 40) as f32 + 0.5) / (1u64 << 24) as f32
            };
            (-2.0 * unit().ln()).sqrt() * (2.0 * PI * unit()).cos()
        }
    }

    /// White noise shaped to `gain` of the frequency (cycles per pixel), a spread of about 1
    /// where the gain is 1.
    fn shaped(seed: u64, gain: impl Fn(f32) -> f32) -> Vec<f32> {
        let mut noise = Noise(seed);
        let fft = Fft::new(SIDE);
        let mut v: Vec<[f32; 2]> = (0..SIDE * SIDE).map(|_| [noise.next(), 0.0]).collect();
        fft.forward_2d(&mut v);
        let n = (SIDE * SIDE) as f32;
        for (i, p) in v.iter_mut().enumerate() {
            let f = |k: usize| k.min(SIDE - k) as f32 / SIDE as f32;
            let g = gain(f(i % SIDE).hypot(f(i / SIDE))) / n;
            *p = [p[0] * g, p[1] * g];
        }
        // A second forward transform goes back, mirrored.
        fft.forward_2d(&mut v);
        v.into_iter().map(|p| p[0]).collect()
    }

    /// A scan whose left half is plain and whose right half has detail with a natural (1/f)
    /// spectrum up to `end` cycles per pixel, under grain worn down by `grain`.
    fn film_of(contrast: f32, end: f32, grain: impl Fn(f32) -> f32) -> Image {
        let detail = shaped(1, |f| if f > 0.0 && f < end { 0.1 / f } else { 0.0 });
        let grain = shaped(2, grain);
        let mut img = Image::new(SIDE, SIDE);
        for (i, p) in img.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            // The detail sets in over a tile's width: a hard seam would be detail of its own.
            let x = (i % SIDE) as f32 - (SIDE / 2) as f32;
            let on = (x / TILE as f32).clamp(0.0, 1.0);
            // It is also a little darker there: grain is the same in density.
            let base = 9.0 - 0.2 * on;
            p.fill(
                (base + on * contrast * detail[i] + 0.03 * grain[i])
                    .exp()
                    .round() as u16,
            );
        }
        img
    }

    fn film(end: f32, grain: impl Fn(f32) -> f32) -> Image {
        film_of(0.1, end, grain)
    }

    /// The dpi found, without the margin, over the dpi of the synthetic detail.
    fn found_over(end: f32, r: &Resolve) -> f64 {
        match r.finding {
            Finding::Enough(dpi) => dpi / MARGIN / nyquist_dpi(f64::from(end), r.dpi),
            other => panic!("{end}: {other:?}"),
        }
    }

    #[test]
    fn a_known_cutoff_is_found_within_ten_percent() {
        for end in [0.12, 0.2, 0.3] {
            let r = measure(&film(end, |_| 1.0), 8000.0, None);
            let ratio = found_over(end, &r);
            assert!((0.9..1.1).contains(&ratio), "{end}: {ratio}");
            assert_eq!(r.grain_dpi, None, "white noise never fades");
        }
    }

    #[test]
    fn grain_of_a_size_does_not_move_the_cutoff() {
        // Grain at half its power at 0.22 cycles per pixel.
        let grain = |f: f32| (-(f / 0.37).powi(2)).exp();
        let r = measure(&film(0.2, grain), 8000.0, None);
        let ratio = found_over(0.2, &r);
        assert!((0.9..1.1).contains(&ratio), "{ratio}");
        let half = r.grain_dpi.unwrap();
        assert!((3100.0..3900.0).contains(&half), "{half}");
    }

    #[test]
    fn plain_tiles_with_other_noise_tell_nothing() {
        let falling: [f32; BANDS] = std::array::from_fn(|b| 200.0 / (b as f32 + 1.0).powi(2));
        assert!(!stalls(&falling));
        // Measured on a real scan: stronger grain, until the scanner's own noise is over it.
        let grain: [f32; BANDS] = std::array::from_fn(|b| match b {
            10..18 => 2.3,
            _ => falling[b],
        });
        assert!(stalls(&grain));
        // The weave of a fabric, in a part with clear detail.
        let mut weave = falling.map(|d| 10.0 * d);
        weave[10..16].iter_mut().for_each(|r| *r += 9.0);
        assert!(!stalls(&weave));
        assert!(flat(&[5.0; BANDS]) && !flat(&falling), "stronger grain");
    }

    #[test]
    fn detail_up_to_the_limit_of_the_scan_is_not_an_answer() {
        assert_eq!(
            measure(&film_of(0.2, 0.8, |_| 1.0), 2000.0, None).finding,
            Finding::Beyond
        );
    }

    #[test]
    fn scans_that_cannot_tell_say_why() {
        let why = |img: &Image| measure(img, 4000.0, None).finding;
        let small = Image::new(300, 300);
        assert_eq!(why(&small), Finding::Unclear(Unclear::TooSmall));
        // Grain only, then detail everywhere.
        let full = film(0.2, |_| 1.0);
        let part = |left| measure(&full, 4000.0, Some((left, 0, SIDE / 2, SIDE))).finding;
        assert_eq!(part(0), Finding::Unclear(Unclear::NoDetail));
        assert_eq!(part(SIDE / 2), Finding::Unclear(Unclear::NoPlainArea));
        // Too dark: rounding hides the grain.
        let mut dark = film(0.2, |_| 1.0);
        dark.data.iter_mut().for_each(|v| *v /= 400);
        assert_eq!(why(&dark), Finding::Unclear(Unclear::NoDetail));
        // Nothing at all: one value.
        assert!(matches!(why(&Image::new(2000, 2000)), Finding::Unclear(_)));
    }

    #[test]
    fn detail_that_ends_just_below_the_limit_needs_this_scan_and_no_more() {
        assert_eq!(
            measure(&film_of(0.3, 0.4, |_| 1.0), 8000.0, None).finding,
            Finding::Enough(8000.0)
        );
    }

    #[test]
    fn dust_is_not_detail() {
        let clean = film(0.12, |f| (-(f / 0.3).powi(2)).exp());
        let mut dusty = clean.clone();
        // Hard-edged specks, about one in each tile.
        let mut at = Noise(7);
        for _ in 0..80 {
            let mut side = || ((at.next().abs() * 1e4) as usize) % (SIDE - 8);
            let (x0, y0) = (side(), side());
            for y in y0..y0 + 7 {
                for x in x0..x0 + 7 {
                    dusty.data[(y * SIDE + x) * 3..][..3].fill(800);
                }
            }
        }
        // Scratches along the rows, wider than a tile.
        for y in (100..SIDE).step_by(400) {
            for x in 0..SIDE {
                dusty.data[((y + x / 700) * SIDE + x) * 3..][..3].fill(800);
            }
        }
        let (Finding::Enough(a), Finding::Enough(b)) = (
            measure(&clean, 8000.0, None).finding,
            measure(&dusty, 8000.0, None).finding,
        ) else {
            panic!("no answer");
        };
        assert!((b / a - 1.0).abs() < 0.1, "{a} clean, {b} dusty");
    }

    #[test]
    fn a_scan_at_half_the_dpi_gives_the_same_answer() {
        // The same film sampled with half the pixels: the answer is a property of the film.
        let full = film(0.12, |f| (-(f / 0.37).powi(2)).exp());
        let mut half = Image::new(SIDE / 2, SIDE / 2);
        for y in 0..SIDE / 2 {
            for x in 0..SIDE / 2 {
                let mean = [(0, 0), (1, 0), (0, 1), (1, 1)]
                    .map(|(i, j)| u32::from(full.data[((2 * y + j) * SIDE + 2 * x + i) * 3]))
                    .iter()
                    .sum::<u32>()
                    / 4;
                half.data[(y * SIDE / 2 + x) * 3..][..3].fill(mean as u16);
            }
        }
        let (a, b) = (measure(&full, 8000.0, None), measure(&half, 4000.0, None));
        let (Finding::Enough(a), Finding::Enough(b)) = (a.finding, b.finding) else {
            panic!("{a:?} {b:?}");
        };
        assert!((a / b - 1.0).abs() < 0.1, "{a} {b}");
    }
}
