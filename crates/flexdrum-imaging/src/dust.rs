//! Flexdrum's dust and scratch detector, an alternative to FlexColor's local test in
//! [`crate::repair`]. It produces a [`Mask`] that the classic repair fills.
//!
//! Works in density (dust blocks light in every layer, so it is denser than the film around
//! it). Specks: difference of Gaussians at scales from 10 to 300 microns (sized from the dpi),
//! each scale's response divided by its own noise level (median absolute deviation), seeds above
//! a threshold grown down to half of it, then components too big to be dust dropped. Scratches:
//! a thin dense line, found as the density above the mean two pixels either side, averaged along
//! about a millimetre of the line (horizontal and vertical; the drum turns the film along one of
//! them).
//!
//! Each speck candidate that is denser than all around it and about neutral is then scored on
//! cues that tell dust from picture detail without infrared ([`score`]): contrast against the
//! film around it, how fast its density rises over its edge (the camera's lens blurred the picture,
//! only the scanner's blurs dust: [`Candidate::rise_px`]), a flat core, length, and on
//! black-and-white film a tint against the silver. The level sets the least score. Candidates
//! and scratches on a frame or film edge, or outside the pictures frame detection finds, are
//! left out.
//!
//! Limitation, like FlexColor's test: small dense details of the picture (on a negative,
//! specular highlights, stars) can still look like dust, only less often.

use crate::density::DensityScale;
use crate::helpers::{
    Pages, box_pass, box_row, gaussian_blur, median_and_robust_sigma, median_high, percentile,
};
use crate::image::Image;
use crate::repair::{Marks, Mask, state};

mod lines;
mod stream;
pub use lines::{End, Line, Section};

/// Speck densities are relative, so full scale serves.
const SCALE: DensityScale = DensityScale::full_scale();

/// Smallest and largest speck diameter looked for, in micrometres.
const SPECK_MIN_UM: f64 = 10.0;
const SPECK_MAX_UM: f64 = 300.0;
/// Scale step of the difference of Gaussians.
const STEP: f32 = 1.6;
/// Least density a speck stands above its surroundings, for a threshold `t` (see [`threshold`]):
/// 0.03 (about 7 % less light) at level 50, 0.012 at 100, 0.055 at 0. Fainter bumps are grain or
/// picture, however unusual at their scale.
fn min_excess(t: f32) -> f32 {
    0.03 * (t / 7.0).powi(2)
}

fn px_per_um(dpi: f64) -> f64 {
    dpi / 25_400.0
}

/// Threshold in noise units for a level (DustLevel / 100): 50 gives 7, 100 gives 4.5.
fn threshold(level: f64) -> f32 {
    (4.5 + 5.0 * (1.0 - level.clamp(0.0, 1.0))) as f32
}

/// Rows the detector works on at a time, plus a margin each side (see [`margin`]).
const BAND: usize = 1024;
/// Side of the central crop the noise levels are measured on.
const SAMPLE: usize = 1024;
/// Distance between the places the speck search measures its noise at, mm, and its limits in
/// pixels: more than one picture area wide, and enough pixels for a robust measure.
const LOCAL_MM: f64 = 6.0;
const LOCAL_PX: std::ops::RangeInclusive<usize> = 256..=1024;
/// Least noise of a place, as a share of the central crop's: blank film or clipped light has next
/// to none, and a speck there would grow over everything around it.
const LOCAL_LEAST: f32 = 0.25;

/// Marks dust (state 8) and scratches (state 2) on linear 14-bit RGB at `dpi`.
///
/// The noise levels come from a central crop, and the speck search's from places all over the scan
/// where the film is smoother than there ([`SpeckNoise`]). The image is worked on in bands of a fixed
/// size, so the mask of a scan is the same however its render is split up, and memory stays
/// bounded at full resolution: a band's filters run a row at a time, holding only the rows they
/// still need. Each stage runs on every core, splitting only where pixels are independent, so the
/// mask is the same on any number of cores.
pub fn detect(linear: &Image, dpi: f64, level: f64) -> Mask {
    detect_marks(linear, dpi, level).to_mask()
}

/// [`detect`] as [`Marks`], with no full-size mask on the way.
pub fn detect_marks(linear: &Image, dpi: f64, level: f64) -> Marks {
    detect_with_report(linear, dpi, level).0
}

/// What the speck search saw on a scan: how many candidates it weighed and why it dropped the
/// ones it did. Each candidate counts once, under the first test it failed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub candidates: usize,
    pub kept: usize,
    /// Bigger than the largest dust.
    pub too_big: usize,
    /// Not denser than every direction around it, or not about as dense in each channel.
    pub not_isolated: usize,
    /// On a frame's edge or outside the pictures (rebate, holder).
    pub frame_edge: usize,
    /// Scored below the level's threshold (see [`Candidate::score`]).
    pub low_score: usize,
    /// Scratch pieces (a line's part in a band of rows) left out on frame or film edges.
    pub edge_lines: usize,
    /// Scratches at any angle marked (see [`lines`]), each counted once.
    pub lines: usize,
}

/// [`detect`], and what the speck search kept and dropped.
pub fn detect_report(linear: &Image, dpi: f64, level: f64) -> (Mask, Report) {
    let (marks, report) = detect_with_report(linear, dpi, level);
    (marks.to_mask(), report)
}

fn detect_with_report(linear: &Image, dpi: f64, level: f64) -> (Marks, Report) {
    let (scratch, cands, report, _) = search(linear, dpi, level);
    let specks: Vec<&[usize]> = cands
        .iter()
        .filter(|c| c.kept)
        .map(|c| &c.pixels[..])
        .collect();
    let marks = marked((linear.width, linear.height), scratch, &specks);
    (marks, report)
}

/// The marks of Auto's scratches and of the specks `specks` finds: it is given the test for a
/// point (in pixels) that lies inside the pictures, and gives the pixels of the ones to mark.
pub(crate) fn with_scratches(
    linear: &Image,
    dpi: f64,
    level: f64,
    specks: impl FnOnce(&dyn Fn(f32, f32) -> bool) -> Vec<usize>,
) -> Marks {
    let size = (linear.width, linear.height);
    if size.0 < 8 || size.1 < 8 || dpi <= 0.0 || level <= 0.0 {
        return Marks::new(size.0, size.1);
    }
    let film = Film::find(linear, dpi);
    let scratch = search_in(linear, dpi, level, &film).0;
    let specks = specks(&|x, y| !film.outside(x, y));
    marked(size, scratch, &[&specks])
}

/// `scratch` (in raster order) and the pixels of `specks`, each speck with a one pixel ring for
/// its soft edge over pixels that are not scratches.
fn marked((w, h): (usize, usize), scratch: Vec<usize>, specks: &[&[usize]]) -> Marks {
    let ring = || {
        specks
            .iter()
            .copied()
            .flatten()
            .flat_map(|&i| {
                let (x, y) = (i % w, i / w);
                (y.saturating_sub(1)..(y + 2).min(h)).flat_map(move |yy| {
                    (x.saturating_sub(1)..(x + 2).min(w)).map(move |xx| yy * w + xx)
                })
            })
            .filter(|i| scratch.binary_search(i).is_err())
    };
    // Counted first rather than grown by doubling, which would leave each smaller buffer
    // resident (#186), then sorted and deduplicated in place.
    let mut all = Pages::<usize>::zeroed(ring().count());
    for (o, i) in all.iter_mut().zip(ring()) {
        *o = i;
    }
    all.sort_unstable();
    let mut n = 0;
    for k in 0..all.len() {
        if n == 0 || all[k] != all[n - 1] {
            all[n] = all[k];
            n += 1;
        }
    }
    let ring = &all[..n];
    // Both sorted and apart: merged in raster order, with no full-size mask or second copy.
    let n = scratch.len() + ring.len();
    let (mut at, mut states) = (Vec::with_capacity(n), Vec::with_capacity(n));
    let (mut s, mut r) = (
        scratch.into_iter().peekable(),
        ring.iter().copied().peekable(),
    );
    loop {
        let next = match (s.peek(), r.peek()) {
            (Some(&a), Some(&b)) if a < b => s.next().map(|i| (i, state::SCRATCH)),
            (_, Some(_)) => r.next().map(|i| (i, state::DUST)),
            (Some(_), None) => s.next().map(|i| (i, state::SCRATCH)),
            (None, None) => None,
        };
        let Some((i, st)) = next else { break };
        at.push(i);
        states.push(st);
    }
    Marks::from_sorted(w, h, at, states)
}

/// Every speck candidate Auto weighed on a scan, with its cues and score, for measuring the
/// detector (candidates rejected before scoring are left out).
pub fn candidates(linear: &Image, dpi: f64, level: f64) -> Vec<Candidate> {
    search(linear, dpi, level).1
}

/// Every scratch at any angle Auto weighed on a scan (see [`Line`]), for measuring the detector.
pub fn lines(linear: &Image, dpi: f64, level: f64) -> Vec<Line> {
    search(linear, dpi, level).3
}

/// The scratch pixels (in raster order), the scored speck candidates, the counts, and the lines
/// weighed.
fn search(linear: &Image, dpi: f64, level: f64) -> (Vec<usize>, Vec<Candidate>, Report, Vec<Line>) {
    let (w, h) = (linear.width, linear.height);
    if w < 8 || h < 8 || dpi <= 0.0 || level <= 0.0 {
        return (Vec::new(), Vec::new(), Report::default(), Vec::new());
    }
    let film = Film::find(linear, dpi);
    search_in(linear, dpi, level, &film)
}

/// [`search`] with the pictures already found.
fn search_in(
    linear: &Image,
    dpi: f64,
    level: f64,
    film: &Film,
) -> (Vec<usize>, Vec<Candidate>, Report, Vec<Line>) {
    let (w, h) = (linear.width, linear.height);
    let mut scratch = Vec::new();
    let mut report = Report::default();
    let t = threshold(level);
    let levels = Levels::measure(linear, dpi);
    let noise = SpeckNoise::measure(linear, dpi, &levels);
    let m = margin(dpi);
    let mut cands = Vec::new();
    let mut axis = Vec::new();
    for y0 in (0..h).step_by(BAND) {
        let y1 = (y0 + BAND).min(h);
        let (c0, c1) = (y0.saturating_sub(m), (y1 + m).min(h));
        let hb = c1 - c0;
        let dens = Dens::new(linear, c0);
        let mut class = classify(linear, c0, hb, dpi, t, &levels, &noise);
        // The scan's own border is where the film or the holder ends.
        let reach = speck_reach(dpi);
        let on_edge = |x: usize, y: usize| {
            let border = x < reach || x + reach >= w || c0 + y < reach || c0 + y + reach >= h;
            border
                || film.scratch_on_edge(x as f32, (c0 + y) as f32)
                || straight_edge(dens, w, hb, (x, y), dpi) > FRAME_STEP
        };
        let keep = (y0 - c0) * w..(y1 - c0) * w;
        let (found, dropped) = scratches(dens, &mut class, w, hb, dpi, on_edge);
        report.edge_lines += dropped;
        axis.extend(found.into_iter().map(|mut s| {
            s.core.retain(|i| keep.contains(i));
            for i in s.core.iter_mut().chain(&mut s.pixels) {
                *i += c0 * w;
            }
            s
        }));
        let rgb = &linear.data[c0 * w * 3..c1 * w * 3];
        let found = specks(dens, &mut class, rgb, (w, hb, c0), dpi, t, &levels, &noise);
        for f in found {
            // A speck near a band's seam is found from both bands; the band holding its first
            // pixel keeps it.
            let first = c0 + f.first / w;
            if !(y0..y1).contains(&first) {
                continue;
            }
            report.candidates += 1;
            match f.measured {
                None if f.too_big => report.too_big += 1,
                None => report.not_isolated += 1,
                Some(c) => cands.push(c.offset(c0 * w, w)),
            }
        }
    }
    let picture = picture_lines(&axis);
    for (s, _) in axis.iter().zip(picture).filter(|(_, picture)| !picture) {
        scratch.extend(&s.core);
    }
    let (found, dropped) = lines::search(
        linear,
        &levels.geometry,
        &levels.lines,
        t,
        film,
        dpi,
        &mut scratch,
    );
    scratch.sort_unstable();
    scratch.dedup();
    report.edge_lines += dropped;
    report.lines = found.iter().filter(|l| l.kept).count();
    let silver = Silver::of(&cands, &levels);
    let cut = score_threshold(level);
    for c in &mut cands {
        c.on_edge = film.outside(c.x, c.y) || c.step > FRAME_STEP;
        c.score = score(c, silver.as_ref());
        c.kept = !c.on_edge && c.score >= cut && c.rise_px.is_none_or(|r| r <= PICTURE_RISE_PX);
        if c.on_edge {
            report.frame_edge += 1;
        } else if c.kept {
            report.kept += 1;
        } else {
            report.low_score += 1;
        }
    }
    (scratch, cands, report, found)
}

/// Context rows a band needs: the widest blur, a speck's reach, half a scratch length.
fn margin(dpi: f64) -> usize {
    let (_, smax) = speck_sigmas(dpi);
    (background_sigma(smax) * 3.0).ceil() as usize + speck_reach(dpi) + line_len(dpi) / 2 + 4
}

/// Noise levels of the detector's filter responses on this scan.
struct Levels {
    /// Per difference-of-Gaussians scale.
    dog: Vec<f32>,
    /// Density above the background.
    excess: f32,
    /// Line responses, vertical then horizontal: per pixel, and averaged along the line.
    ridge: [f32; 2],
    along: [f32; 2],
    /// Red and blue density less green, above the background (the grain's color noise), mean of
    /// the two.
    chroma: f32,
    /// Differences of neighboring pixels along rows.
    diff: f32,
    /// The search for scratches at any angle.
    geometry: lines::Geometry,
    lines: lines::Levels,
}

impl Levels {
    /// Measured on the central `SAMPLE` square (or less) of the scan.
    fn measure(linear: &Image, dpi: f64) -> Levels {
        let (w, h) = (linear.width.min(SAMPLE), linear.height.min(SAMPLE));
        let (x0, y0) = ((linear.width - w) / 2, (linear.height - h) / 2);
        let lut = lut();
        let d = cropped(linear, (x0, x0 + w), (y0, y0 + h), |p| px_density(lut, p));
        let (_, smax) = speck_sigmas(dpi);
        let (dog, excess) = speck_noise(&d, w, h, dpi);
        let raw = [true, false].map(|vertical| ridge(&d, w, h, vertical));
        let ridge = [0, 1].map(|i| noise(&raw[i]));
        let along = [0, 1].map(|i| noise(&along(&raw[i], w, h, ridge[i], dpi, i == 0)));
        let chroma = [0, 2]
            .map(|c| {
                let dc = less_green(linear, c, (x0, x0 + w), (y0, y0 + h));
                noise(&self::excess(&dc, w, h, smax))
            })
            .iter()
            .sum::<f32>()
            / 2.0;
        let diff = noise(&Pages::fill(w - 1, h, |y, row| {
            for (o, p) in row.iter_mut().zip(d[y * w..(y + 1) * w].windows(2)) {
                *o = p[1] - p[0];
            }
        }));
        let geometry = lines::Geometry::at(dpi);
        let lines = lines::Levels::measure(&d, w, h, &geometry);
        Levels {
            dog,
            excess,
            ridge,
            along,
            chroma,
            diff,
            geometry,
            lines,
        }
    }
}

/// The noise of the density `d` at each scale of the speck search, and above the background.
fn speck_noise(d: &[f32], w: usize, h: usize, dpi: f64) -> (Vec<f32>, f32) {
    let (smin, smax) = speck_sigmas(dpi);
    let mut fine = gaussian_blur(d, w, h, smin);
    let dog = dog_scales(smin, smax)
        .map(|(_, sigma)| {
            let coarse = gaussian_blur(d, w, h, sigma);
            let n = noise(&sub(&fine, &coarse, w));
            fine = coarse;
            n
        })
        .collect();
    (dog, noise(&excess(d, w, h, smax)))
}

/// The speck search's noise over the scan, measured on a grid of places and interpolated between
/// them. A picture's detail counts as noise where it is measured, so one level for the whole
/// scan, from a central subject with much detail, hides dust on smooth film elsewhere. Where the
/// film is rougher than the central crop, that crop's level stays: the score weighs the texture
/// there ([`Candidate::texture`]).
struct SpeckNoise {
    /// Pixels a grid cell covers, and the grid's columns and rows.
    cell: (f32, f32),
    cols: usize,
    rows: usize,
    /// Per place, row by row: each difference-of-Gaussians scale, then the excess density.
    places: Vec<Vec<f32>>,
}

impl SpeckNoise {
    /// Rows that share one set of levels.
    const STEP: usize = 16;

    fn measure(linear: &Image, dpi: f64, central: &Levels) -> SpeckNoise {
        let (w, h) = (linear.width, linear.height);
        let apart = ((LOCAL_MM * dpi / 25.4) as usize).clamp(*LOCAL_PX.start(), *LOCAL_PX.end());
        let (cols, rows) = (w.div_ceil(apart), h.div_ceil(apart));
        let cell = (w as f32 / cols as f32, h as f32 / rows as f32);
        // Half the distance each way, so a quarter of the scan is measured.
        let side = (apart / 2).max(*LOCAL_PX.start() / 2);
        let span = |k: usize, cell: f32, len: usize| {
            let side = side.min(len);
            let from = ((k as f32 + 0.5) * cell) as usize;
            let from = from.saturating_sub(side / 2).min(len - side);
            (from, from + side)
        };
        let most: Vec<f32> = central
            .dog
            .iter()
            .copied()
            .chain([central.excess])
            .collect();
        let lut = lut();
        let places = flexdrum_pool::map(0..cols * rows, |i| {
            let (xs, ys) = (span(i % cols, cell.0, w), span(i / cols, cell.1, h));
            let d = cropped(linear, xs, ys, |p| px_density(lut, p));
            let (dog, excess) = speck_noise(&d, xs.1 - xs.0, ys.1 - ys.0, dpi);
            dog.into_iter()
                .chain([excess])
                .zip(&most)
                .map(|(n, &most)| n.clamp(LOCAL_LEAST * most, most))
                .collect()
        });
        SpeckNoise {
            cell,
            cols,
            rows,
            places,
        }
    }

    /// The two grid lines around `at` (pixels) and how far it is from the first to the second.
    fn between(at: usize, cell: f32, n: usize) -> (usize, usize, f32) {
        let p = ((at as f32 + 0.5) / cell - 0.5).clamp(0.0, (n - 1) as f32);
        let a = p as usize;
        (a, (a + 1).min(n - 1), p - a as f32)
    }

    /// Level `k` at a pixel of the scan.
    fn at(&self, k: usize, x: usize, y: usize) -> f32 {
        let (x0, x1, fx) = Self::between(x, self.cell.0, self.cols);
        let (y0, y1, fy) = Self::between(y - y % Self::STEP, self.cell.1, self.rows);
        let row = |y: usize| {
            let v = |x: usize| self.places[y * self.cols + x][k];
            v(x0) + (v(x1) - v(x0)) * fx
        };
        row(y0) + (row(y1) - row(y0)) * fy
    }

    /// The grain's excess density at a pixel of the scan.
    fn excess(&self, x: usize, y: usize) -> f32 {
        self.at(self.places[0].len() - 1, x, y)
    }
}

/// Density of channel `c` less green's, columns `x0..x1` of rows `y0..y1`.
fn less_green(linear: &Image, c: usize, xs: (usize, usize), ys: (usize, usize)) -> Pages<f32> {
    let lut = lut();
    let d = |v: u16| lut[usize::from(v.min(16383))];
    cropped(linear, xs, ys, |p| d(p[c]) - d(p[1]))
}

/// `f` of each pixel in columns `x0..x1` of rows `y0..y1`.
fn cropped(
    linear: &Image,
    (x0, x1): (usize, usize),
    (y0, y1): (usize, usize),
    f: impl Fn(&[u16; 3]) -> f32 + Sync,
) -> Pages<f32> {
    Pages::fill(x1 - x0, y1 - y0, |y, row| {
        let src = &linear.row(y0 + y).as_chunks::<3>().0[x0..x1];
        for (o, p) in row.iter_mut().zip(src) {
            *o = f(p);
        }
    })
}

/// The density table ([`DensityScale::lut`]) of [`SCALE`].
fn lut() -> &'static [f32] {
    static LUT: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    LUT.get_or_init(|| SCALE.lut())
}

/// Mean density of a pixel's three channels.
fn px_density(lut: &[f32], p: &[u16; 3]) -> f32 {
    let d = |v: u16| lut[usize::from(v.min(16383))];
    (d(p[0]) + d(p[1]) + d(p[2])) / 3.0
}

/// The density of rows `c0..` of a scan, read a pixel at a time (index `i` from the first row's
/// start): the band's density without a copy.
#[derive(Clone, Copy)]
struct Dens<'a> {
    linear: &'a Image,
    c0: usize,
    lut: &'a [f32],
}

impl<'a> Dens<'a> {
    fn new(linear: &'a Image, c0: usize) -> Dens<'a> {
        Dens {
            linear,
            c0,
            lut: lut(),
        }
    }

    fn at(&self, i: usize) -> f32 {
        let j = (self.c0 * self.linear.width + i) * 3;
        let p = &self.linear.data[j..j + 3];
        px_density(self.lut, &[p[0], p[1], p[2]])
    }

    /// The densities of each channel at the pixel of the scan nearest `(x, y)`.
    fn channels(&self, x: f32, y: f32) -> [f32; 3] {
        let (w, h) = (self.linear.width, self.linear.height);
        let x = (x.round().max(0.0) as usize).min(w - 1);
        let y = (self.c0 + y.round().max(0.0) as usize).min(h - 1);
        let j = (y * w + x) * 3;
        [0, 1, 2].map(|c| self.lut[usize::from(self.linear.data[j + c].min(16383))])
    }
}

/// `a - b`, rows `w` wide.
fn sub(a: &[f32], b: &[f32], w: usize) -> Pages<f32> {
    Pages::fill(w, a.len() / w.max(1), |y, row| {
        for ((o, a), b) in row.iter_mut().zip(&a[y * w..]).zip(&b[y * w..]) {
            *o = a - b;
        }
    })
}

/// `f` of each sample of `v`, rows `w` wide.
fn map(v: &[f32], w: usize, f: impl Fn(f32) -> f32 + Sync) -> Pages<f32> {
    Pages::fill(w, v.len() / w.max(1), |y, row| {
        for (o, &v) in row.iter_mut().zip(&v[y * w..]) {
            *o = f(v);
        }
    })
}

/// Smallest and largest Gaussian of the speck search at `dpi`.
fn speck_sigmas(dpi: f64) -> (f32, f32) {
    let k = px_per_um(dpi);
    let smin = ((SPECK_MIN_UM * k) as f32 / 2.83).max(0.5);
    (smin, ((SPECK_MAX_UM * k) as f32 / 2.83).max(smin))
}

/// (fine, coarse) Gaussians of each difference-of-Gaussians scale.
fn dog_scales(smin: f32, smax: f32) -> impl Iterator<Item = (f32, f32)> {
    std::iter::successors(Some(smin), move |&s| (s < smax).then_some(s * STEP))
        .map(|s| (s, s * STEP))
}

fn background_sigma(smax: f32) -> f32 {
    (smax * STEP * STEP).max(3.0)
}

/// Density above a background wider than the largest speck.
fn excess(d: &[f32], w: usize, h: usize, smax: f32) -> Pages<f32> {
    sub(d, &gaussian_blur(d, w, h, background_sigma(smax)), w)
}

/// Half the largest speck, in pixels, plus one.
fn speck_reach(dpi: f64) -> usize {
    (SPECK_MAX_UM * px_per_um(dpi) / 2.0).ceil() as usize + 1
}

/// Shortest scratch, about a millimetre, in pixels.
fn line_len(dpi: f64) -> usize {
    ((dpi / 25.4) as usize).clamp(9, 201)
}

/// Robust standard deviation (1.4826 times the median absolute deviation) of a sample of `v`.
fn noise(v: &[f32]) -> f32 {
    let step = (v.len() / 200_000).max(1);
    let mut s: Vec<f32> = v.iter().step_by(step).copied().collect();
    median_and_robust_sigma(&mut s).map_or(1e-4, |(_, sigma)| sigma)
}

/// A connected region the speck search found in a band, and its cues when it passed the size and
/// isolation tests.
struct Found {
    /// Its first pixel in scan order.
    first: usize,
    too_big: bool,
    measured: Option<Candidate>,
}

/// Bits of a band's classes ([`classify`]) holding each search's: its seeds are 2, the pixels
/// they grow over 1.
const LINES_V: u32 = 0;
const LINES_H: u32 = 2;
const SPECKS: u32 = 4;

/// 2 above `hi`, 1 above `lo` (`lo < hi`), else 0.
fn class(v: f32, hi: f32, lo: f32) -> u8 {
    if v > hi { 2 } else { u8::from(v > lo) }
}

/// The filters of the scratch and speck searches over rows `c0..c0 + h` of `linear`, in
/// classes for their [`components`], one byte a pixel ([`LINES_V`], [`LINES_H`], [`SPECKS`]).
/// Each filter runs down the band a row at a time on a thread of its own.
fn classify(
    linear: &Image,
    c0: usize,
    h: usize,
    dpi: f64,
    t: f32,
    levels: &Levels,
    noise: &SpeckNoise,
) -> Pages<u8> {
    use stream::{Density, Down, Gauss, Map, Rows};
    let w = linear.width;
    let r = line_len(dpi) / 2;
    let clamp = |i: usize| {
        let c = 3.0 * levels.ridge[i];
        move |v: f32| v.clamp(-c, c)
    };
    let mut streams: Vec<Box<dyn Rows + '_>> = Vec::new();
    // Scratches along columns: the ridge across each row, averaged down the columns.
    let (cv, mut ridge_row) = (clamp(0), vec![0f32; w]);
    streams.push(Box::new(Down::new(
        Map::new(Density::new(linear, c0), move |_, row: &mut [f32]| {
            for (x, o) in ridge_row.iter_mut().enumerate() {
                *o = if x >= 2 && x + 2 < w {
                    cv((row[x] - row[x - 2]).min(row[x] - row[x + 2]))
                } else {
                    0.0
                };
            }
            row.copy_from_slice(&ridge_row);
        }),
        w,
        h,
        r,
    )));
    // Along rows: the ridge across each column, averaged along the row.
    let (ch, dens, mut ridge_col) = (clamp(1), Dens::new(linear, c0), vec![0f32; w]);
    streams.push(Box::new(Map::new(
        Density::new(linear, c0),
        move |y, row: &mut [f32]| {
            for (x, o) in ridge_col.iter_mut().enumerate() {
                *o = if y >= 2 && y + 2 < h {
                    ch((row[x] - dens.at((y - 2) * w + x)).min(row[x] - dens.at((y + 2) * w + x)))
                } else {
                    0.0
                };
            }
            box_row(&ridge_col, row, r);
        },
    )));
    // Specks: the blurs of the differences of Gaussians, finest first, then the background.
    let (smin, smax) = speck_sigmas(dpi);
    let scales: Vec<(f32, f32)> = dog_scales(smin, smax).collect();
    for sigma in std::iter::once(smin)
        .chain(scales.iter().map(|&(_, sc)| sc))
        .chain([background_sigma(smax)])
    {
        streams.push(Box::new(Gauss::new(Density::new(linear, c0), w, h, sigma)));
    }
    let mut out = Pages::<u8>::zeroed(w * h);
    let (hv, hh) = (levels.along[0], levels.along[1]);
    // Clamped edges bias a blur within about three sigmas of the border; that scale does not
    // look there.
    let bounds: Vec<usize> = scales
        .iter()
        .map(|&(_, sc)| ((sc * 3.0).ceil() as usize).min(w / 2).min(h / 2))
        .collect();
    let lut = lut();
    let mut z = vec![0f32; w];
    // The noise along the row: each scale's, then the excess density's.
    let mut near = vec![vec![0f32; w]; scales.len() + 1];
    stream::zip(streams, w, h, |y, rows| {
        let (lines, rest) = rows.split_at(2);
        let (blurs, bg) = rest.split_at(rest.len() - 1);
        if y == 0 || (c0 + y).is_multiple_of(SpeckNoise::STEP) {
            for (k, row) in near.iter_mut().enumerate() {
                for (x, n) in row.iter_mut().enumerate() {
                    *n = noise.at(k, x, c0 + y);
                }
            }
        }
        let (dog, grain) = near.split_at(scales.len());
        z.fill(0.0);
        for ((&b, dn), pair) in bounds.iter().zip(dog).zip(blurs.windows(2)) {
            if y < b || y >= h - b {
                continue;
            }
            let (fine, coarse) = (&pair[0], &pair[1]);
            for x in b..w - b {
                z[x] = z[x].max((fine[x] - coarse[x]) / dn[x]);
            }
        }
        let d = linear.row(c0 + y).as_chunks::<3>().0;
        for (x, o) in out[y * w..(y + 1) * w].iter_mut().enumerate() {
            let e = px_density(lut, &d[x]) - bg[0][x];
            // Seeds keep their place even when the pixel itself is barely above the grain.
            let ext = if z[x] > t && e > min_excess(t) {
                f32::MAX
            } else {
                e / grain[0][x]
            };
            *o = class(lines[0][x] / hv, t, t * 0.6) << LINES_V
                | class(lines[1][x] / hh, t, t * 0.6) << LINES_H
                | class(ext, f32::MAX / 2.0, 3.0) << SPECKS;
        }
    });
    out
}

/// Seeds above `t` noise units at any scale. A candidate is the seed's connected pixels that are
/// denser than the background (a Gaussian wider than the largest speck) by more than three times
/// the grain ([`classify`]). Those bigger than the largest dust, or not [`isolated`], are
/// dropped; the rest are measured for scoring.
#[allow(clippy::too_many_arguments)]
fn specks(
    d: Dens,
    class: &mut [u8],
    rgb: &[u16],
    (w, h, c0): (usize, usize, usize),
    dpi: f64,
    t: f32,
    levels: &Levels,
    noise: &SpeckNoise,
) -> Vec<Found> {
    let k = px_per_um(dpi);
    let max_area =
        (std::f64::consts::PI * (SPECK_MAX_UM * k / 2.0).powi(2) * 2.0).max(9.0) as usize;
    let reach = speck_reach(dpi);
    let found = |comp: Vec<usize>| {
        // Dense picture areas (on a negative, the highlights) connect into regions far bigger
        // than any speck.
        let (x0, x1, y0, y1) = comp.iter().fold((w, 0, h, 0), |(a, b, c, d), &i| {
            (a.min(i % w), b.max(i % w), c.min(i / w), d.max(i / w))
        });
        let too_big = comp.len() > max_area || x1 - x0 >= 2 * reach || y1 - y0 >= 2 * reach;
        let measured = (!too_big)
            .then(|| measure(d, rgb, (w, h, c0), &comp, levels, noise, t))
            .flatten();
        Found {
            first: comp[0],
            too_big,
            measured: measured.map(|mut c| {
                c.rise_px = c.rise_px.map(|r| r / fine(dpi));
                c.step = straight_edge(d, w, h, (mx_px(&comp, w), my_px(&comp, w)), dpi);
                c
            }),
        }
    };
    // Each candidate is measured on its own, in parts on the worker pool, kept in order.
    let mut comps = components(class, w, h, SPECKS);
    let per = comps.len().div_ceil(flexdrum_pool::threads()).max(64);
    let mut parts = Vec::new();
    while comps.len() > per {
        let rest = comps.split_off(per);
        parts.push(std::mem::replace(&mut comps, rest));
    }
    parts.push(comps);
    flexdrum_pool::map(parts, |part| {
        part.into_iter().map(&found).collect::<Vec<_>>()
    })
    .into_iter()
    .flatten()
    .collect()
}

/// One speck candidate of Auto and its cues. Densities are of the scan (full scale); grain units
/// are the pixel-level grain of the excess density near it ([`SpeckNoise`]).
#[derive(Clone, Debug, Default)]
pub struct Candidate {
    /// Centroid, pixels.
    pub x: f32,
    pub y: f32,
    pub area: usize,
    /// Densest pixel over the densest small patch around it, in units of the grain there.
    pub contrast: f32,
    /// Roughness of the film in a ring around it: differences of neighboring pixels there
    /// against the same on the whole scan. About 1 on plain film, more in textured picture.
    pub texture: f32,
    /// Density step of a long straight edge along rows or columns next to it (a frame or film
    /// edge, the holder), seen on both sides of the candidate along the edge.
    pub step: f32,
    /// Width of its edge (between the contours at 20 % and 80 % of its excess density), pixels.
    pub edge_px: f32,
    /// Edge width over the radius at half its excess: about 1 for a blurred point (a star, a
    /// highlight), less for a blob with a plateau or a hard rim, more for a thin fiber.
    pub edge: f32,
    /// How gradually its density rises over its edge: its excess over the slope there, pixels.
    /// About 3 for anything on the film, imaged only by the scanner's lens; more for picture,
    /// which the camera's lens blurred first. Pixels of 3200 dpi in a finer scan. None when it is
    /// too small to tell.
    pub rise_px: Option<f32>,
    /// Roughness of its core (above 80 % of its excess, less its rim): differences of
    /// neighboring pixels there against the same on the whole scan. None when the core is too
    /// small to tell.
    pub interior: Option<f32>,
    /// Long axis over short axis.
    pub elongation: f32,
    /// How far its color is from the frame's silver, in units of the candidates' spread; None
    /// unless the film's grain is about neutral (black-and-white).
    pub chroma_dev: Option<f32>,
    /// On a frame's edge or outside the pictures.
    pub on_edge: bool,
    /// 0 to 1, how much it looks like dust (see [`score`]).
    pub score: f32,
    pub kept: bool,
    /// Excess density of red and blue over green, relative to the mean excess.
    chroma: [f32; 2],
    pixels: Vec<usize>,
}

impl Candidate {
    /// Moved from band rows to scan rows: `off` pixels, `w` wide.
    fn offset(mut self, off: usize, w: usize) -> Candidate {
        self.y += (off / w) as f32;
        self.pixels.iter_mut().for_each(|i| *i += off);
        self
    }
}

/// A candidate's cues if it is denser than the film all around it: its densest pixel stands out
/// against the densest of eight small patches just outside it (in every direction), by
/// [`min_excess`] and by four times the grain, and it is about as much denser in each channel as
/// in the others (dust is opaque, so neutral). Picture detail (hair, an eye, a wire) continues
/// in some direction, and is often colored; dust on the film is neither.
fn measure(
    d: Dens,
    rgb: &[u16],
    (w, h, c0): (usize, usize, usize),
    comp: &[usize],
    levels: &Levels,
    local: &SpeckNoise,
    t: f32,
) -> Option<Candidate> {
    let top = comp
        .iter()
        .copied()
        .max_by(|&a, &b| d.at(a).total_cmp(&d.at(b)))?;
    let peak = d.at(top);
    let (sx, sy) = comp
        .iter()
        .fold((0usize, 0usize), |(a, b), &i| (a + i % w, b + i / w));
    let (cx, cy) = ((sx / comp.len()) as isize, (sy / comp.len()) as isize);
    let grain = local.excess(cx as usize, c0 + cy as usize);
    let r = ((comp.len() as f32 / std::f32::consts::PI).sqrt() + 3.0).round() as isize;
    let patch = |x: isize, y: isize| {
        let mut s = 0.0;
        for yy in y - 1..=y + 1 {
            for xx in x - 1..=x + 1 {
                let (xx, yy) = (xx.clamp(0, w as isize - 1), yy.clamp(0, h as isize - 1));
                s += d.at(yy as usize * w + xx as usize);
            }
        }
        s / 9.0
    };
    let diag = (r as f32 * std::f32::consts::FRAC_1_SQRT_2).round() as isize;
    let spots = [
        (r, 0),
        (-r, 0),
        (0, r),
        (0, -r),
        (diag, diag),
        (diag, -diag),
        (-diag, diag),
        (-diag, -diag),
    ];
    let around = spots
        .iter()
        .map(|&(dx, dy)| patch(cx + dx, cy + dy))
        .fold(f32::MIN, f32::max);
    if peak - around <= min_excess(t).max(4.0 * grain) {
        return None;
    }
    // Per channel: the speck's densest pixel against the mean of the eight spots.
    let dens = |i: usize, c: usize| SCALE.density(f32::from(rgb[i * 3 + c]));
    let at = |dx: isize, dy: isize| {
        let x = (cx + dx).clamp(0, w as isize - 1) as usize;
        let y = (cy + dy).clamp(0, h as isize - 1) as usize;
        y * w + x
    };
    let ring = [0, 1, 2].map(|c| {
        spots
            .iter()
            .map(|&(dx, dy)| dens(at(dx, dy), c))
            .sum::<f32>()
            / 8.0
    });
    let excess = [0, 1, 2].map(|c| dens(top, c) - ring[c]);
    let mean = excess.iter().sum::<f32>() / 3.0;
    if !excess.iter().all(|&e| e >= 0.4 * mean) {
        return None;
    }

    // Edge and core: contours of the excess over the mean of the eight patches, counted in a
    // window around the candidate.
    let bg = spots
        .iter()
        .map(|&(dx, dy)| patch(cx + dx, cy + dy))
        .sum::<f32>()
        / 8.0;
    let c = (peak - bg).max(1e-6);
    let (x0, x1, y0, y1) = comp.iter().fold((w, 0, h, 0), |(a, b, c, d), &i| {
        (a.min(i % w), b.max(i % w), c.min(i / w), d.max(i / w))
    });
    // Contours are counted within a few pixels of the candidate, so grain and picture further
    // out do not count.
    const NEAR: usize = 3;
    let (wx0, wx1) = (x0.saturating_sub(NEAR), (x1 + NEAR + 1).min(w));
    let (wy0, wy1) = (y0.saturating_sub(NEAR), (y1 + NEAR + 1).min(h));
    let ww = wx1 - wx0;
    let mut near = vec![false; ww * (wy1 - wy0)];
    for &i in comp {
        let (x, y) = (i % w, i / w);
        for yy in y.saturating_sub(NEAR).max(wy0)..(y + NEAR + 1).min(wy1) {
            for xx in x.saturating_sub(NEAR).max(wx0)..(x + NEAR + 1).min(wx1) {
                near[(yy - wy0) * ww + xx - wx0] = true;
            }
        }
    }
    let above = |x: usize, y: usize, f: f32| {
        (wx0..wx1).contains(&x)
            && (wy0..wy1).contains(&y)
            && near[(y - wy0) * ww + x - wx0]
            && d.at(y * w + x) - bg > f * c
    };
    let mut n = [0usize; 3];
    // Pixels over half the excess with a neighbor under it: the half contour's length.
    let mut rim = 0usize;
    for y in wy0..wy1 {
        for x in wx0..wx1 {
            for (n, f) in n.iter_mut().zip([0.2, 0.5, 0.8]) {
                *n += usize::from(above(x, y, f));
            }
            if above(x, y, 0.5) {
                let out = |xx: usize, yy: usize| !above(xx, yy, 0.5);
                let edge = out(x.wrapping_sub(1), y)
                    || out(x + 1, y)
                    || out(x, y.wrapping_sub(1))
                    || out(x, y + 1);
                rim += usize::from(edge);
            }
        }
    }
    // The film in a ring just outside: how textured the picture is there, from differences of
    // neighboring pixels (so a smooth gradient does not count) against the same on the scan.
    let mut diffs = Vec::new();
    let (inner, outer) = (NEAR + 1, NEAR + 5);
    let (ry0, ry1) = (y0.saturating_sub(outer), (y1 + outer + 1).min(h));
    let (rx0, rx1) = (x0.saturating_sub(outer), (x1 + outer).min(w - 1));
    for y in ry0..ry1 {
        for x in rx0..rx1 {
            let inside = y + inner >= y0 && y <= y1 + inner && x + inner >= x0 && x <= x1 + inner;
            if !inside {
                diffs.push(d.at(y * w + x + 1) - d.at(y * w + x));
            }
        }
    }
    let texture = (noise(&diffs) / levels.diff).max(0.5);
    // The band between the 20 % and 80 % contours over the half contour's length; for a small
    // round speck, whose rim is mostly corners, the difference of the contours' radii.
    let radius = |n: usize| (n as f32 / std::f32::consts::PI).sqrt();
    let edge_px = ((radius(n[0]) - radius(n[2])).max(0.0))
        .min(n[0].saturating_sub(n[2]) as f32 / rim.max(1) as f32);
    let edge = edge_px / radius(n[1]).max(0.5);

    // Differences of neighboring pixels along rows inside its core, against the same on the
    // scan: about 1 where grain shows through, less for an opaque blob.
    // The core less its rim, where the blur of the edge still slopes.
    let core = |i: usize| d.at(i) - bg > 0.8 * c;
    let deep = |i: usize| {
        let (x, y) = (i % w, i / w);
        x > 0
            && y > 0
            && x + 1 < w
            && y + 1 < h
            && core(i)
            && core(i - 1)
            && core(i + 1)
            && core(i - w)
            && core(i + w)
    };
    let inside: Vec<f32> = comp
        .iter()
        .filter(|&&i| deep(i) && deep(i + 1))
        .map(|&i| d.at(i + 1) - d.at(i))
        .collect();
    let interior = (inside.len() >= CORE_MIN).then(|| noise(&inside) / levels.diff);

    // Shape from the second moments of its pixels.
    let n = comp.len() as f32;
    let (mx, my) = (sx as f32 / n, sy as f32 / n);
    let (mut sxx, mut syy, mut sxy) = (1.0 / 12.0, 1.0 / 12.0, 0.0);
    for &i in comp {
        let (dx, dy) = ((i % w) as f32 - mx, (i / w) as f32 - my);
        sxx += dx * dx / n;
        syy += dy * dy / n;
        sxy += dx * dy / n;
    }
    let (tr, det) = (sxx + syy, sxx * syy - sxy * sxy);
    let disc = (tr * tr / 4.0 - det).max(0.0).sqrt();
    let elongation = ((tr / 2.0 + disc) / (tr / 2.0 - disc).max(1e-6)).sqrt();

    // Color of the excess, summed over the candidate.
    let mut sum = [0f32; 3];
    for &i in comp {
        for (ch, s) in sum.iter_mut().enumerate() {
            *s += dens(i, ch) - ring[ch];
        }
    }
    let sm = (sum.iter().sum::<f32>() / 3.0).max(1e-6);
    let kernel = dense_core(d, w, comp, bg, c);
    Some(Candidate {
        x: mx,
        y: my,
        area: comp.len(),
        rise_px: rise(d, w, h, &kernel),
        pixels: kernel,
        contrast: (peak - around) / grain,
        texture,
        edge_px,
        edge,
        interior,
        elongation,
        chroma: [(sum[0] - sum[1]) / sm, (sum[2] - sum[1]) / sm],
        ..Candidate::default()
    })
}

/// The candidate's pixels that hold its excess density `c` over the film `bg`. A small speck on a
/// faint dense patch (a ripple, a clump of grain) grows over the patch; when most of its pixels
/// are that faint, only the speck is left, so the repair does not cover picture around it. A
/// faint fiber with a dense knot stays whole: it is long for its width.
fn dense_core(d: Dens, w: usize, comp: &[usize], bg: f32, c: f32) -> Vec<usize> {
    /// Its diagonal over its mean width, from which it is a fiber. A real one with a knot had 11,
    /// patches 4 to 7.
    const LONG: usize = 8;
    let core: Vec<usize> = comp
        .iter()
        .copied()
        .filter(|&i| d.at(i) - bg > 0.3 * c)
        .collect();
    if core.is_empty() || 3 * core.len() >= comp.len() {
        return comp.to_vec();
    }
    let (x0, x1, y0, y1) = comp.iter().fold((w, 0, usize::MAX, 0), |(a, b, c, d), &i| {
        (a.min(i % w), b.max(i % w), c.min(i / w), d.max(i / w))
    });
    let long = (x1 - x0 + 1).pow(2) + (y1 - y0 + 1).pow(2) >= LONG * comp.len();
    if long { comp.to_vec() } else { core }
}

/// Least pixels in a candidate for its edge's slope to tell dust from picture.
const RISE_MIN: usize = 25;

/// [`Candidate::rise_px`] of the pixels `comp`: the excess over the slope at each pixel of its
/// edge (where the density crosses the middle of the excess), the lower quartile. Taken on a
/// lightly smoothed copy.
fn rise(d: Dens, w: usize, h: usize, comp: &[usize]) -> Option<f32> {
    if comp.len() < RISE_MIN {
        return None;
    }
    // Pixels this near the candidate hold its edge; a ring past them, the film.
    const NEAR: usize = 2;
    const RING: usize = 5;
    let (x0, x1, y0, y1) = comp.iter().fold((w, 0, h, 0), |(a, b, c, d), &i| {
        (a.min(i % w), b.max(i % w), c.min(i / w), d.max(i / w))
    });
    // The window also holds the smoothing's and the slope's neighbors.
    let m = RING + 2;
    if x0 < m || y0 < m || x1 + m >= w || y1 + m >= h {
        return None;
    }
    let (ox, oy) = (x0 - m, y0 - m);
    let (ww, wh) = (x1 - x0 + 1 + 2 * m, y1 - y0 + 1 + 2 * m);
    let raw: Vec<f32> = (0..ww * wh)
        .map(|i| d.at((oy + i / ww) * w + ox + i % ww))
        .collect();
    // 1 2 1 each way.
    let mut s = raw.clone();
    for y in 1..wh - 1 {
        for x in 1..ww - 1 {
            let row = |y: usize| raw[y * ww + x - 1] + 2.0 * raw[y * ww + x] + raw[y * ww + x + 1];
            s[y * ww + x] = (row(y - 1) + 2.0 * row(y) + row(y + 1)) / 16.0;
        }
    }
    let local = |i: usize| (i / w - oy) * ww + i % w - ox;
    // 2 within `NEAR` of the candidate, 1 within `RING`.
    let mut zone = vec![0u8; ww * wh];
    for (r, v) in [(RING, 1), (NEAR, 2)] {
        for &i in comp {
            let i = local(i);
            for y in i / ww - r..=i / ww + r {
                zone[y * ww + i % ww - r..=y * ww + i % ww + r].fill(v);
            }
        }
    }
    let mut film: Vec<f32> = (0..s.len())
        .filter(|&i| zone[i] == 1)
        .map(|i| s[i])
        .collect();
    let bg = median_high(&mut film)?;
    // The excess is each edge pixel's own, the densest within `REACH` of it: a fiber is not as
    // dense all along, and its faint parts are as sharp.
    const REACH: isize = 4;
    let mut inside = vec![f32::MIN; s.len()];
    for &i in comp {
        inside[local(i)] = s[local(i)] - bg;
    }
    let mut rises: Vec<f32> = (0..s.len())
        .filter(|&i| zone[i] == 2)
        .filter_map(|i| {
            let at = |dx: isize, dy: isize| (i as isize + dy * ww as isize + dx) as usize;
            let c = (-REACH..=REACH)
                .flat_map(|dy| (-REACH..=REACH).map(move |dx| (dx, dy)))
                .map(|(dx, dy)| inside[at(dx, dy)])
                .fold(0f32, f32::max);
            if !(0.3 * c..0.8 * c).contains(&(s[i] - bg)) {
                return None;
            }
            let side = |x: isize| s[at(x, -1)] + 2.0 * s[at(x, 0)] + s[at(x, 1)];
            let level = |y: isize| s[at(-1, y)] + 2.0 * s[at(0, y)] + s[at(1, y)];
            let slope = (side(1) - side(-1)).hypot(level(1) - level(-1)) / 8.0;
            Some(c / slope.max(1e-6))
        })
        .collect();
    if rises.len() < 6 {
        return None;
    }
    percentile(&mut rises, 0.25)
}

/// Least density step of a straight edge next to a candidate for it to count as a frame or film
/// edge: about a third of the light, more than picture edges along the scan's axes reach.
const FRAME_STEP: f32 = 0.45;

fn mx_px(comp: &[usize], w: usize) -> usize {
    comp.iter().map(|&i| i % w).sum::<usize>() / comp.len()
}

fn my_px(comp: &[usize], w: usize) -> usize {
    comp.iter().map(|&i| i / w).sum::<usize>() / comp.len()
}

/// The density step of the strongest straight edge along columns (or rows) passing within
/// [`speck_reach`] and some pixels of `(cx, cy)`: the difference of the film's mean density
/// either side of it (a few pixels off the edge, so a thin line is no step), over about a
/// millimetre before and after the point along the edge. The lesser of those two, which must
/// agree in sign. Frame and film edges and the holder run straight for centimetres; picture
/// edges rarely do, and rarely along the scan's axes.
fn straight_edge(d: Dens, w: usize, h: usize, (cx, cy): (usize, usize), dpi: f64) -> f32 {
    const GAP: isize = 3;
    const SIDE: isize = 8;
    let len = line_len(dpi);
    let k = speck_reach(dpi) as isize + 4;
    let mut best = 0f32;
    for vertical in [true, false] {
        // Along: the edge's direction; across: the profile's.
        let (along, across, n_along, n_across) = if vertical {
            (cy, cx, h, w)
        } else {
            (cx, cy, w, h)
        };
        let at = |a: usize, c: isize| {
            let c = c.clamp(0, n_across as isize - 1) as usize;
            if vertical {
                d.at(a * w + c)
            } else {
                d.at(c * w + a)
            }
        };
        let halves = [
            along.saturating_sub(len)..along.saturating_sub(k as usize),
            (along + k as usize + 1).min(n_along)..(along + len + 1).min(n_along),
        ];
        if halves.iter().any(|r| r.len() < len / 2) {
            continue;
        }
        let reach = k + GAP + SIDE;
        let profiles = halves.map(|r| {
            let n = r.len() as f32;
            (-reach..=reach)
                .map(|o| r.clone().map(|a| at(a, across as isize + o)).sum::<f32>() / n)
                .collect::<Vec<f32>>()
        });
        let side = |p: &[f32], i: isize, dir: isize| {
            (GAP..GAP + SIDE)
                .map(|o| p[(i + dir * o) as usize])
                .sum::<f32>()
                / SIDE as f32
        };
        for i in (GAP + SIDE)..(2 * reach + 1 - GAP - SIDE) {
            let step = |p: &[f32]| side(p, i, 1) - side(p, i, -1);
            let (a, b) = (step(&profiles[0]), step(&profiles[1]));
            if a * b > 0.0 {
                best = best.max(a.abs().min(b.abs()));
            }
        }
    }
    best
}

/// Least pairs of neighboring pixels in a candidate's core for its interior to be measured.
const CORE_MIN: usize = 9;

/// The film's own color of the candidates (their median chroma) and its spread, when the film's
/// grain is about neutral (black-and-white film), against which dust's slight tint shows.
struct Silver {
    chroma: [f32; 2],
    spread: [f32; 2],
}

impl Silver {
    /// Grain whose color noise is under this share of its density noise counts as neutral.
    const NEUTRAL: f32 = 0.5;

    fn of(cands: &[Candidate], levels: &Levels) -> Option<Silver> {
        if cands.len() < 8 || levels.chroma > Self::NEUTRAL * levels.excess {
            return None;
        }
        let stats = |k: usize| {
            let mut v: Vec<f32> = cands.iter().map(|c| c.chroma[k]).collect();
            median_and_robust_sigma(&mut v)
        };
        let (Some(r), Some(b)) = (stats(0), stats(1)) else {
            return None;
        };
        Some(Silver {
            chroma: [r.0, b.0],
            spread: [r.1, b.1],
        })
    }

    /// How far a candidate's color is from the silver's, in units of the candidates' spread.
    fn deviation(&self, c: &Candidate) -> f32 {
        (0..2)
            .map(|k| (c.chroma[k] - self.chroma[k]).abs() / self.spread[k])
            .fold(0.0, f32::max)
    }
}

/// A picture found on the scan, cm.
struct Picture {
    center: (f32, f32),
    half: (f32, f32),
    /// Sine and cosine of its skew.
    turn: (f32, f32),
}

/// Where the pictures are on the scan, from frame detection (`detect`), to leave frame and film
/// edges and the rebate out of the dust search.
struct Film {
    pictures: Vec<Picture>,
    /// cm per pixel.
    cm: f32,
    /// How precisely detection places a picture's edge, cm: one pixel of its work copy.
    precision: f32,
}

impl Film {
    /// How far inside a picture's edge a scratch piece must be, cm. Scratches are not scored,
    /// so lines along a frame edge that the straight-edge test misses are left out this way.
    const SCRATCH_EDGE_CM: f32 = 0.05;
    /// Least confidence of a found picture to rely on: a picture found only in part would
    /// leave real dust outside it.
    const CONFIDENT: f32 = 0.5;
    /// Shortest side of a picture to rely on, cm (Minox frames are 0.8 x 1.1 cm).
    const SMALLEST_CM: f32 = 0.8;

    fn find(linear: &Image, dpi: f64) -> Film {
        let cm = (2.54 / dpi) as f32;
        let found = crate::detect::detect(
            linear,
            &crate::detect::DetectOptions {
                size_cm: (linear.width as f32 * cm, linear.height as f32 * cm),
                positive: None,
                nominal_cm: None,
            },
        );
        let pictures = found
            .pictures()
            .filter(|f| {
                f.confidence >= Self::CONFIDENT && f.size.0.min(f.size.1) >= Self::SMALLEST_CM
            })
            .map(|f| {
                let (s, c) = f.skew_deg.to_radians().sin_cos();
                Picture {
                    center: f.center,
                    half: (f.size.0 / 2.0, f.size.1 / 2.0),
                    turn: (s, c),
                }
            })
            .collect();
        let long = linear.width.max(linear.height) as f32;
        let precision = cm * (long / crate::detect::WORK_SIDE as f32).max(1.0);
        Film {
            pictures,
            cm,
            precision,
        }
    }

    /// Whether a speck at a point (pixels) is outside every picture. With no picture found with
    /// confidence, nothing is. Inside, even within detection's precision of an edge, scoring and
    /// the straight-edge test tell dust from picture and frame edge.
    fn outside(&self, x: f32, y: f32) -> bool {
        self.within(x, y, 0.0)
    }

    /// Whether a scratch piece at a point (pixels) is outside every picture or near an edge.
    fn scratch_on_edge(&self, x: f32, y: f32) -> bool {
        self.within(x, y, Self::SCRATCH_EDGE_CM.max(self.precision))
    }

    /// Whether a point (pixels) is clearly outside every picture, by more than a scratch piece's
    /// margin. With no picture found with confidence, nothing is.
    fn beyond(&self, x: f32, y: f32) -> bool {
        self.within(x, y, -Self::SCRATCH_EDGE_CM.max(self.precision))
    }

    /// Whether a point (pixels) is less than `inset` cm inside every picture.
    fn within(&self, x: f32, y: f32, inset: f32) -> bool {
        let (x, y) = (x * self.cm, y * self.cm);
        !self.pictures.is_empty()
            && !self.pictures.iter().any(|p| {
                let ((px, py), (hw, hh), (s, c)) = (p.center, p.half, p.turn);
                let (dx, dy) = (x - px, y - py);
                let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
                hw - u.abs() > inset && hh - v.abs() > inset
            })
    }
}

/// The least score a candidate needs at a level (DustLevel / 100).
fn score_threshold(level: f64) -> f32 {
    (0.8 * (1.0 - level.clamp(0.0, 1.0))) as f32
}

/// The widest edge (pixels from 20 to 80 % of the excess) dust shows: the scanner's own spread.
/// On the owner's 848 scans at 3200 dpi, 9 in 10 dust specks had edges under 2.5 to 2.7 px. The
/// 848 zooms its lens to the scan's width, so this stays about the same in pixels at any dpi;
/// a scan reduced after scanning has sharper edges in pixels, which only makes the cue milder.
const SCANNER_EDGE_PX: f32 = 2.6;

/// The most [`Candidate::rise_px`] of nearly all dust, and what only picture reaches: a candidate
/// past the second is not dust at any level. On the owner's 848 scans at 3200 dpi (#219), nearly
/// all dust and fibers had 2.7 to 3.6, and stage lights, lamps and reflections 4 to 10.
const DUST_RISE_PX: f32 = 3.6;
const PICTURE_RISE_PX: f32 = 4.5;

/// How much finer than those scans one at `dpi` is, 1 for a coarser one. A finer scan spreads the
/// same blur over more pixels, so rises are given in pixels of 3200 dpi. In a coarser one the
/// pixels limit the sharpest edge, and dust rises over as many as at 3200.
fn fine(dpi: f64) -> f32 {
    (dpi / 3200.0).max(1.0) as f32
}

/// Edge width over the radius at half the excess of a blurred point (a Gaussian: 0.96; 0.9 to
/// 1.15 counted in pixels). A
/// defocused or opaque particle has a plateau or a hard rim (less), a fiber is thin (more).
const POINT_EDGE: f32 = 1.0;

/// How much a candidate looks like dust, 0 to 1: a hand-weighted logistic model of its cues.
/// - Dust lies on the film whatever the picture, so it often sits on plain film and stands
///   well above the grain around it; grain clumps and picture detail do not.
/// - Dust is imaged only through the scanner's lens, so its edge is no wider than the
///   scanner's spread ([`SCANNER_EDGE_PX`]), while stars and highlights also passed the
///   camera's lens and the emulsion.
/// - Fibers are long; dust is opaque, so its core has no grain; on black-and-white film it is
///   slightly tinted against the silver.
fn score(c: &mut Candidate, silver: Option<&Silver>) -> f32 {
    c.chroma_dev = silver.map(|s| s.deviation(c));
    let local = c.contrast / c.texture;
    let mut z = -0.3;
    z += 2.0 * (local / 4.5).ln().clamp(-2.0, 1.25);
    z -= 0.8 * c.texture.ln().clamp(0.0, 2.0);
    // More blurred than the scanner's spread. A small candidate's edge is all there is to go by:
    // a little against it in general, and much if the profile is a blurred point's.
    if let Some(r) = c.rise_px {
        z -= 4.0 * (r - DUST_RISE_PX).max(0.0);
    } else {
        let wide = (c.edge_px - SCANNER_EDGE_PX).max(0.0);
        let point = 1.0 - ((c.edge - POINT_EDGE).abs() / 0.25).min(1.0);
        z -= (1.0 * wide).min(2.0) + point * (3.0 * wide).min(8.0);
    }
    if let Some(i) = c.interior {
        z -= (i - 1.0).clamp(-1.0, 2.0);
    }
    z += 0.3 * (c.elongation - 2.0).clamp(0.0, 3.0);
    if let Some(dev) = c.chroma_dev {
        z += 0.2 * (dev - 2.0).clamp(0.0, 2.0);
    }
    1.0 / (1.0 + (-z).exp())
}

/// Connected regions (8-neighbors) of pixels of class 1 or 2 that contain one of class 2, in the
/// classes at bit `at` of `class` (see [`classify`]), which it clears.
fn components(class: &mut [u8], w: usize, h: usize, at: u32) -> Vec<Vec<usize>> {
    let of = |c: u8| c >> at & 3;
    let mut out = Vec::new();
    for start in 0..w * h {
        if of(class[start]) != 2 {
            continue;
        }
        let mut comp = vec![start];
        class[start] &= !(3 << at);
        let mut next = 0;
        while next < comp.len() {
            let i = comp[next];
            next += 1;
            let (x, y) = (i % w, i / w);
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    let j = yy * w + xx;
                    if of(class[j]) != 0 {
                        class[j] &= !(3 << at);
                        comp.push(j);
                    }
                }
            }
        }
        out.push(comp);
    }
    out
}

/// How much denser a pixel is than both pixels two to either side, across a vertical (or
/// horizontal) line: the lesser of the two differences, so the dense side of an edge scores
/// nothing.
fn ridge(d: &[f32], w: usize, h: usize, vertical: bool) -> Pages<f32> {
    Pages::fill(w, h, |y, row| {
        for (x, out) in row.iter_mut().enumerate() {
            let (a, b) = if vertical {
                (
                    x.checked_sub(2).map(|x| y * w + x),
                    (x + 2 < w).then(|| y * w + x + 2),
                )
            } else {
                (
                    y.checked_sub(2).map(|y| y * w + x),
                    (y + 2 < h).then(|| (y + 2) * w + x),
                )
            };
            if let (Some(a), Some(b)) = (a, b) {
                let c = d[y * w + x];
                *out = (c - d[a]).min(c - d[b]);
            }
        }
    })
}

/// `ridge` averaged along the line, each sample first limited to three times the grain so a
/// single speck on the line's path cannot pass for a line.
fn along(ridge: &[f32], w: usize, h: usize, noise: f32, dpi: f64, vertical: bool) -> Pages<f32> {
    let c = 3.0 * noise;
    box_pass(
        &map(ridge, w, |v| v.clamp(-c, c)),
        w,
        h,
        line_len(dpi) / 2,
        !vertical,
    )
}

/// A line along the rows or columns, as one band shows it.
struct AxisLine {
    vertical: bool,
    pixels: Vec<usize>,
    /// Those of its dense core: the box average smears the line along its length.
    core: Vec<usize>,
    section: Option<lines::Section>,
}

/// Thin dense lines along rows or columns, at least about a millimetre long ([`classify`]),
/// except those whose middle (pixels) `on_edge` puts on a frame or film edge, and how many it
/// left out there.
fn scratches(
    d: Dens,
    class: &mut [u8],
    w: usize,
    h: usize,
    dpi: f64,
    on_edge: impl Fn(usize, usize) -> bool,
) -> (Vec<AxisLine>, usize) {
    let len = line_len(dpi);
    let mut found = Vec::new();
    let mut dropped = 0;
    for (at, vertical) in [(LINES_V, true), (LINES_H, false)] {
        for comp in components(class, w, h, at) {
            let (mut lo, mut hi) = (usize::MAX, 0);
            for &i in &comp {
                let p = if vertical { i / w } else { i % w };
                lo = lo.min(p);
                hi = hi.max(p);
            }
            let extent = hi - lo + 1;
            // A line: long along its direction and only a few pixels across on average.
            if extent >= len && comp.len() <= extent * 4 {
                if on_edge(mx_px(&comp, w), my_px(&comp, w)) {
                    dropped += 1;
                    continue;
                }
                let core = |&i: &usize| ridge_at(d, w, h, i, vertical) > 0.0;
                found.push(AxisLine {
                    vertical,
                    core: comp.iter().copied().filter(core).collect(),
                    section: lines::section(d, 1.0, (w, h), &centre_line(&comp, w, vertical), dpi),
                    pixels: comp,
                });
            }
        }
    }
    (found, dropped)
}

/// Which of `found` (pixels of the scan) are lines of the picture. The parts of one line that
/// several bands show share pixels, and are judged together, so it is marked in all or in none.
fn picture_lines(found: &[AxisLine]) -> Vec<bool> {
    let mut group: Vec<usize> = (0..found.len()).collect();
    let mut owner = std::collections::HashMap::new();
    for (n, s) in found.iter().enumerate() {
        for &i in &s.pixels {
            let (a, b) = (*owner.entry((s.vertical, i)).or_insert(n), n);
            let (a, b) = (group[a], group[b]);
            if a != b {
                group.iter_mut().filter(|g| **g == b).for_each(|g| *g = a);
            }
        }
    }
    // The mean of the parts' sections, by their pixels.
    let mut sums = vec![(0f32, 0f32, 0f32); found.len()];
    for (s, &g) in found.iter().zip(&group) {
        if let Some(c) = s.section {
            let n = s.pixels.len() as f32;
            let (rise, tint, all) = &mut sums[g];
            *rise += n * c.rise_px;
            *tint += n * c.tint;
            *all += n;
        }
    }
    group
        .iter()
        .map(|&g| {
            let (rise, tint, n) = sums[g];
            let (rise_px, tint) = (rise / n, tint / n);
            n > 0.0 && lines::Section { rise_px, tint }.is_picture(false)
        })
        .collect()
}

/// The middle of a line's pixels at each step along it.
fn centre_line(comp: &[usize], w: usize, vertical: bool) -> Vec<(f32, f32)> {
    let mut at = std::collections::BTreeMap::<usize, (usize, usize)>::new();
    for &i in comp {
        let (x, y) = (i % w, i / w);
        let (along, across) = if vertical { (y, x) } else { (x, y) };
        let (sum, n) = at.entry(along).or_default();
        *sum += across;
        *n += 1;
    }
    at.into_iter()
        .map(|(along, (sum, n))| {
            let (a, c) = (along as f32, sum as f32 / n as f32);
            if vertical { (c, a) } else { (a, c) }
        })
        .collect()
}

/// [`ridge`] at pixel `i`.
fn ridge_at(d: Dens, w: usize, h: usize, i: usize, vertical: bool) -> f32 {
    let (x, y) = (i % w, i / w);
    let (a, b) = if vertical {
        (x.checked_sub(2).map(|_| i - 2), (x + 2 < w).then(|| i + 2))
    } else {
        (
            y.checked_sub(2).map(|_| i - 2 * w),
            (y + 2 < h).then(|| i + 2 * w),
        )
    };
    match (a, b) {
        (Some(a), Some(b)) => {
            let c = d.at(i);
            (c - d.at(a)).min(c - d.at(b))
        }
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repair::tests::{add_specks, grainy, speck_layout};
    use crate::repair::{self, Params};

    #[test]
    fn a_smooth_grainy_scan_has_no_dust() {
        let img = grainy(300, 200, 21);
        let m = detect(&img, 3200.0, 0.5);
        assert!(m.marked() < 10, "{} false marks", m.marked());
    }

    /// Specks of radius 1 to 3 px and a faint vertical scratch on a grainy gradient at 3200 dpi.
    #[test]
    fn synthetic_specks_and_a_scratch_are_found() {
        let (w, h) = (400, 300);
        let clean = grainy(w, h, 11);
        let mut img = clean.clone();
        let specks = speck_layout(w, h);
        let hit = add_specks(&mut img, &specks);
        // A scratch one pixel wide, 15 % darker, down most of column 205.
        let mut line = Vec::new();
        for y in 30..270 {
            let i = y * w + 205;
            for c in 0..3 {
                img.data[i * 3 + c] = (f64::from(img.data[i * 3 + c]) * 0.85) as u16;
            }
            line.push(i);
        }
        let m = detect(&img, 3200.0, 0.5);
        let found = specks
            .iter()
            .filter(|&&(cx, cy, _)| m.get(cx, cy) == state::DUST)
            .count();
        let recall = found as f64 / specks.len() as f64;
        let damaged: std::collections::HashSet<usize> = hit.iter().chain(&line).copied().collect();
        let near = |i: usize| {
            let (x, y) = (i % w, i / w);
            (y.saturating_sub(1)..(y + 2).min(h)).any(|yy| {
                (x.saturating_sub(1)..(x + 2).min(w)).any(|xx| damaged.contains(&(yy * w + xx)))
            })
        };
        let marked: Vec<usize> = (0..w * h).filter(|&i| m.data[i] != state::CLEAN).collect();
        let precision = marked.iter().filter(|&&i| near(i)).count() as f64 / marked.len() as f64;
        let scratch =
            line.iter().filter(|&&i| m.data[i] != state::CLEAN).count() as f64 / line.len() as f64;
        let (out, _) = repair::apply(
            &img,
            &Params {
                level: 0.5,
                dpi: 3200.0,
                grain: false,
                fill: repair::Fill::FlexColor,
            },
            Some(m.clone()),
        );
        let err = |a: &Image, px: &[usize]| {
            px.iter()
                .map(|&i| {
                    (0..3)
                        .map(|c| f64::from(a.data[i * 3 + c].abs_diff(clean.data[i * 3 + c])))
                        .sum::<f64>()
                        / 3.0
                })
                .sum::<f64>()
                / px.len() as f64
        };
        println!(
            "auto: {} specks, recall {:.3}, scratch coverage {:.3}, {} marked px, precision {:.3}, speck error {:.0} -> {:.0}, scratch error {:.0} -> {:.0}",
            specks.len(),
            recall,
            scratch,
            marked.len(),
            precision,
            err(&img, &hit),
            err(&out, &hit),
            err(&img, &line),
            err(&out, &line),
        );
        assert!(recall > 0.95, "recall {recall}");
        assert!(precision > 0.9, "precision {precision}");
        assert!(scratch > 0.9, "scratch coverage {scratch}");
        assert!(err(&out, &hit) < err(&img, &hit) * 0.1);
        assert!(err(&out, &line) < err(&img, &line) * 0.5);
    }

    /// Detail in the middle of the scan does not hide faint specks on smooth film beside it, and
    /// adds no marks on the grain there.
    #[test]
    fn a_rough_center_does_not_hide_dust_on_smooth_film() {
        let (w, h) = (2400, 1000);
        let mut img = grainy(w, h, 5);
        let scale = |img: &mut Image, x: usize, y: usize, k: f64| {
            for v in &mut img.data[(y * w + x) * 3..][..3] {
                *v = (f64::from(*v) * k) as u16;
            }
        };
        for y in 0..h {
            for x in 700..1700 {
                let (fx, fy) = (x as f64, y as f64);
                let wave = (fx * 0.9).sin() * (fy * 0.8).cos();
                scale(&mut img, x, y, 10f64.powf(-0.12 * (wave + 1.0)));
            }
        }
        let clean = detect(&img, 3200.0, 0.5);
        let specks: Vec<(usize, usize)> = (100..h - 100)
            .step_by(100)
            .flat_map(|y| (100..500).step_by(100).map(move |x| (x, y)))
            .collect();
        for &(x, y) in &specks {
            for (dx, dy) in (0..9).map(|i| (i % 3, i / 3)) {
                scale(&mut img, x + dx, y + dy, 0.7);
            }
        }
        let m = detect(&img, 3200.0, 0.5);
        let found = specks
            .iter()
            .filter(|&&(x, y)| m.get(x + 1, y + 1) == state::DUST)
            .count();
        assert!(
            found * 10 >= specks.len() * 9,
            "{found} of {}",
            specks.len()
        );
        let smooth = (0..w * h)
            .filter(|i| i % w < 600 && clean.data[*i] != state::CLEAN)
            .count();
        assert!(smooth < 40, "{smooth} false marks");
    }

    /// What the fixture holds: (center x, center y) of each object, by kind.
    struct Fixture {
        img: Image,
        dust: Vec<(usize, usize)>,
        stars: Vec<(usize, usize)>,
        specular: Vec<(usize, usize)>,
    }

    /// A grainy 3200 dpi scan with dust (sharp opaque specks of radius 1 to 4 px and short
    /// fibers) on the left, stars (dense dots blurred by a camera lens, sigma 2.5 to 3.5 px) in the
    /// middle, and specular dots (small blurred dense dots) in textured picture on the right,
    /// all seen through a slightly soft scanner lens.
    fn fixture() -> Fixture {
        let (w, h) = (720, 540);
        let mut img = grainy(w, h, 7);
        // Multiplies a pixel's light by 10^-dd: dd density more.
        let dense = |img: &mut Image, x: usize, y: usize, dd: f64| {
            let i = (y * w + x) * 3;
            for c in 0..3 {
                img.data[i + c] = (f64::from(img.data[i + c]) * 10f64.powf(-dd)) as u16;
            }
        };
        // Textured picture on the right: crossing waves of 0.25 D, some 12 px across.
        for y in 0..h {
            for x in 470..w {
                let (fx, fy) = (x as f64, y as f64);
                let t = (fx * 0.5).sin() * (fy * 0.43).cos() + (0.31 * fx + 0.37 * fy).sin();
                dense(&mut img, x, y, 0.05 * (t + 2.0));
            }
        }
        // Opaque dust lets through a fixed sliver of light, with no grain: a sixth of the film's
        // mean level there.
        let opaque = |img: &mut Image, x: usize, y: usize| {
            let base = 5000.0 + 4000.0 * x as f64 / w as f64 + 1500.0 * y as f64 / h as f64;
            let i = (y * w + x) * 3;
            for (c, k) in [1.0, 0.8, 0.6].into_iter().enumerate() {
                img.data[i + c] = (base * k / 6.0) as u16;
            }
        };
        let mut dust = Vec::new();
        for (k, y) in (80..h - 80).step_by(38).enumerate() {
            for (j, x) in (80..240).step_by(40).enumerate() {
                let r = 1 + (k + j) % 4;
                let r2 = (r * r + r) as isize;
                for dy in -(r as isize)..=r as isize {
                    for dx in -(r as isize)..=r as isize {
                        if dx * dx + dy * dy <= r2 {
                            let (px, py) = ((x as isize + dx) as usize, (y as isize + dy) as usize);
                            opaque(&mut img, px, py);
                        }
                    }
                }
                dust.push((x, y));
            }
        }
        // Fibers: arcs one pixel wide, about 20 px long.
        for (k, y) in (100..h - 100).step_by(90).enumerate() {
            let (cx, cy) = (255.0, y as f64);
            let at = |s: usize| {
                let a = s as f64 / 24.0 * 2.0 + k as f64;
                (
                    (cx + 9.0 * a.cos()).round() as usize,
                    (cy + 9.0 * a.sin()).round() as usize,
                )
            };
            for s in 0..24 {
                let (x, y) = at(s);
                opaque(&mut img, x, y);
            }
            dust.push(at(12));
        }
        let blot = |img: &mut Image, (x, y): (usize, usize), sigma: f64, dd: f64| {
            let r = (sigma * 3.0).ceil() as isize;
            for dy in -r..=r {
                for dx in -r..=r {
                    let g = (-((dx * dx + dy * dy) as f64) / (2.0 * sigma * sigma)).exp();
                    let (px, py) = ((x as isize + dx) as usize, (y as isize + dy) as usize);
                    dense(img, px, py, dd * g);
                }
            }
        };
        let mut stars = Vec::new();
        for (k, y) in (80..h - 80).step_by(38).enumerate() {
            for (j, x) in (290..450).step_by(40).enumerate() {
                blot(&mut img, (x, y), [2.5, 3.0, 3.5][(k + j) % 3], 0.78);
                stars.push((x, y));
            }
        }
        let mut specular = Vec::new();
        for y in (80..h - 80).step_by(38) {
            for x in (500..650).step_by(40) {
                blot(&mut img, (x, y), 1.5, 1.0);
                specular.push((x, y));
            }
        }
        // Everything passes the scanner's lens: a 3 x 3 binomial blur (sigma about 0.7 px).
        let src = img.clone();
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                for c in 0..3 {
                    let mut acc = 0u32;
                    for (dy, ky) in [(0, 1), (1, 2), (2, 1)] {
                        for (dx, kx) in [(0, 1), (1, 2), (2, 1)] {
                            let i = ((y + dy - 1) * w + x + dx - 1) * 3 + c;
                            acc += u32::from(src.data[i]) * ky * kx;
                        }
                    }
                    img.data[(y * w + x) * 3 + c] = (acc / 16) as u16;
                }
            }
        }
        Fixture {
            img,
            dust,
            stars,
            specular,
        }
    }

    /// Scoring keeps the dust and drops at least half the stars and specular dots that the
    /// tests before scoring (a candidate denser than all around it and about neutral) let
    /// through, and marks nothing on grain alone.
    #[test]
    fn scoring_keeps_dust_and_drops_look_alikes() {
        let f = fixture();
        let w = f.img.width;
        let m = detect(&f.img, 3200.0, 0.5);
        let cands = candidates(&f.img, 3200.0, 0.5);
        let marked = |&(x, y): &(usize, usize)| {
            (y - 2..=y + 2).any(|yy| (x - 2..=x + 2).any(|xx| m.data[yy * w + xx] == state::DUST))
        };
        // Before scoring, every candidate that passed the tests was kept.
        let candidate = |&(x, y): &(usize, usize)| {
            cands
                .iter()
                .any(|c| (c.x - x as f32).abs() <= 4.0 && (c.y - y as f32).abs() <= 4.0)
        };
        let count = |v: &[(usize, usize)], f: &dyn Fn(&(usize, usize)) -> bool| {
            v.iter().filter(|p| f(p)).count()
        };
        let dust = count(&f.dust, &marked);
        let stars = (count(&f.stars, &candidate), count(&f.stars, &marked));
        let specular = (count(&f.specular, &candidate), count(&f.specular, &marked));
        println!(
            "dust {dust}/{} (candidates {}), stars {}/{} -> {}, specular {}/{} -> {}",
            f.dust.len(),
            count(&f.dust, &candidate),
            stars.0,
            f.stars.len(),
            stars.1,
            specular.0,
            f.specular.len(),
            specular.1
        );
        // Grain clumps: specks kept away from every object.
        let objects: Vec<_> = f.dust.iter().chain(&f.stars).chain(&f.specular).collect();
        let grain = cands
            .iter()
            .filter(|c| c.kept)
            .filter(|c| {
                !objects.iter().any(|&&(x, y)| {
                    (c.x - x as f32).abs() <= 20.0 && (c.y - y as f32).abs() <= 20.0
                })
            })
            .count();
        assert_eq!(grain, 0, "{grain} specks kept on grain alone");
        assert!(dust as f64 >= 0.95 * f.dust.len() as f64);
        assert!(
            stars.0 + specular.0 >= 10,
            "too few look-alikes to test with"
        );
        assert!(2 * (stars.1 + specular.1) <= stars.0 + specular.0);
    }

    /// #219: things in the picture as small as dust but blurred by the camera's lens (a stage's
    /// lamps, small bright reflections) are kept out at every level, while opaque dust as big,
    /// and a long fiber fainter at one end, are marked. A speck on a faint dense patch is marked
    /// without the patch.
    /// A faint fiber (0.13 D) with a dense knot (0.6 D) is marked all along, not at the knot only.
    #[test]
    fn a_faint_fiber_is_marked_past_its_knot() {
        let (w, h) = (500, 400);
        let mut img = grainy(w, h, 29);
        let at = |k: usize| {
            let a = 0.45 + k as f64 / 80.0 * 0.65;
            (200.0 + 60.0 * a.cos(), 170.0 + 60.0 * a.sin())
        };
        for y in 100..300 {
            for x in 150..350 {
                let to = |(cx, cy): (f64, f64)| (x as f64 - cx).hypot(y as f64 - cy);
                let near = (0..=80).map(|k| to(at(k))).fold(f64::MAX, f64::min);
                let line = 0.13 / (1.0 + ((near - 1.4) / 0.4).exp());
                let dd = line.max(0.6 / (1.0 + ((to(at(40)) - 3.0) / 0.4).exp()));
                for c in 0..3 {
                    let v = &mut img.data[(y * w + x) * 3 + c];
                    *v = (f64::from(*v) * 10f64.powf(-dd)) as u16;
                }
            }
        }
        let m = detect(&img, 3200.0, 0.8);
        let marked = |k: &usize| {
            let (x, y) = at(*k);
            m.get(x.round() as usize, y.round() as usize) != 0
        };
        let on = (0..=80).filter(marked).count();
        assert!(on >= 65, "{on} of 81 marked");
    }

    /// Dust of the same size and blur on the film spreads over more pixels at 8000 dpi.
    #[test]
    fn dust_in_a_finer_scan_is_still_dust() {
        let (w, h) = (900, 400);
        let mut img = grainy(w, h, 31);
        let dust: Vec<(f64, f64)> = (0..6).map(|k| (150.0 + 110.0 * k as f64, 200.0)).collect();
        for y in 100..300 {
            for x in 60..840 {
                let to = |(cx, cy): (f64, f64)| (x as f64 - cx).hypot(y as f64 - cy);
                let near = dust.iter().map(|&p| to(p)).fold(f64::MAX, f64::min);
                let dd = 0.6 / (1.0 + ((near - 14.0) / 1.5).exp());
                for c in 0..3 {
                    let v = &mut img.data[(y * w + x) * 3 + c];
                    *v = (f64::from(*v) * 10f64.powf(-dd)) as u16;
                }
            }
        }
        let found = |dpi: f64| {
            let m = detect(&img, dpi, 0.5);
            let on = |p: &&(f64, f64)| m.get(p.0 as usize, p.1 as usize) != 0;
            dust.iter().filter(on).count()
        };
        assert_eq!(found(8000.0), dust.len());
    }

    /// A long line that one band finds blurred and the next sharp is one line, judged once.
    #[test]
    fn a_line_across_bands_is_judged_once() {
        let part = |rows: std::ops::Range<usize>, x: usize, rise_px: f32| AxisLine {
            vertical: true,
            pixels: rows.map(|y| y * 100 + x).collect(),
            core: Vec::new(),
            section: Some(lines::Section { rise_px, tint: 0.1 }),
        };
        let found = [
            part(0..1100, 10, 4.2),
            part(0..900, 50, 5.0),
            part(1000..2100, 10, 3.0),
            part(2000..2400, 10, 4.4),
        ];
        assert_eq!(picture_lines(&found), [false, true, false, false]);
    }

    #[test]
    fn blurred_picture_as_small_as_dust_is_not_marked() {
        let (w, h) = (900, 500);
        let mut img = grainy(w, h, 19);
        // How dense a disc with a blurred rim is at a distance from its center, 0 to 1.
        let disc = |d: f64, r: f64, blur: f64| 1.0 / (1.0 + ((d - r) / (0.6 * blur)).exp());
        let lamps: Vec<(f64, f64, f64)> = (0..6)
            .map(|k| (100.0 + 60.0 * k as f64, 100.0, [17.0, 14.0, 8.0][k % 3]))
            .collect();
        let dust: Vec<(f64, f64, f64)> = (0..6)
            .map(|k| (100.0 + 60.0 * k as f64, 220.0, [9.0, 6.0, 4.0][k % 3]))
            .collect();
        let patches: Vec<(f64, f64)> = (0..4).map(|k| (120.0 + 80.0 * k as f64, 340.0)).collect();
        // The fiber: an arc from dense to a third as dense.
        let fiber: Vec<(f64, f64, f64)> = (0..=60)
            .map(|k| {
                let a = k as f64 / 60.0 * 2.0;
                (
                    600.0 + 22.0 * a.cos(),
                    220.0 + 22.0 * a.sin(),
                    0.6 - 0.4 * k as f64 / 60.0,
                )
            })
            .collect();
        for y in 60..400 {
            for x in 60..700 {
                let to = |cx: f64, cy: f64| (x as f64 - cx).hypot(y as f64 - cy);
                let mut dd = 0.0;
                for &(cx, cy, r) in &lamps {
                    dd += 0.3 * disc(to(cx, cy), r, 3.0);
                }
                for &(cx, cy, r) in &dust {
                    dd += 0.6 * disc(to(cx, cy), r, 0.6);
                }
                for &(cx, cy) in &patches {
                    let d = to(cx, cy);
                    dd += 0.6 * disc(d, 1.5, 0.8) + 0.1 * (-d * d / 72.0).exp();
                }
                let on = fiber
                    .iter()
                    .map(|&(fx, fy, v)| v * (-to(fx, fy).powi(2) / 2.5).exp())
                    .fold(0.0, f64::max);
                dd += on;
                let i = (y * w + x) * 3;
                for v in &mut img.data[i..i + 3] {
                    *v = (f64::from(*v) * 10f64.powf(-dd)) as u16;
                }
            }
        }
        for level in [0.3, 0.5, 1.0] {
            let m = detect(&img, 3200.0, level);
            let marked = |&(x, y, _): &(f64, f64, f64)| m.get(x as usize, y as usize) != 0;
            for c in candidates(&img, 3200.0, level)
                .iter()
                .filter(|c| c.area > 24)
            {
                println!("{level}: {:.0} {:.0} {:?} {}", c.x, c.y, c.rise_px, c.kept);
            }
            assert_eq!(lamps.iter().filter(|p| marked(p)).count(), 0);
            assert_eq!(dust.iter().filter(|p| marked(p)).count(), dust.len());
            if level < 0.5 {
                continue;
            }
            let on = fiber.iter().filter(|p| marked(p)).count();
            assert!(on * 10 >= fiber.len() * 9, "{on} of the fiber");
            for &(cx, cy) in &patches {
                assert!(marked(&(cx, cy, 0.0)));
                assert!(!marked(&(cx + 7.0, cy, 0.0)), "the patch is marked");
            }
        }
    }

    /// What the framed fixture holds: object centers by kind, and where the picture is.
    struct Framed {
        img: Image,
        film: Film,
        inside: Vec<(usize, usize)>,
        /// Dust 3 to 5 px inside the bottom edge, within detection's precision of it.
        edge: Vec<(usize, usize)>,
        rebate: Vec<(usize, usize)>,
        /// Columns of textured picture within 0.5 mm of the right edge, and the picture's rows.
        band: std::ops::Range<usize>,
        rows: std::ops::Range<usize>,
    }

    /// A grainy 3200 dpi negative with one picture, 600 px square, 0.1 D denser than the clear
    /// rebate 150 px wide around it: opaque dust 40 to 54 px inside the picture's left and top
    /// edges (within the 0.5 mm the edge band used to drop), dust 3 to 5 px inside the bottom
    /// edge, dust in the rebate beside them, and textured picture (dense clumps) along the
    /// inside of the right edge. The picture is given, with the precision frame detection has
    /// on a scan 7000 px long (5 px).
    fn framed() -> Framed {
        let (w, h) = (900, 900);
        let picture = 150..750;
        let texture = 640..750;
        // Pixels inside the picture's nearest edge along one axis (negative outside).
        let depth = |v: usize| (v as f64 - picture.start as f64).min(picture.end as f64 - v as f64);
        let mut rng = crate::repair::tests::Rng::new(5);
        // Texture: dense clumps of sigma 2.5 to 3.5 px and 0.1 to 0.3 D, about 9 px apart.
        let bumps: Vec<(f64, f64, f64, f64)> = (0..h / 9)
            .flat_map(|j| (0..texture.len() / 9).map(move |i| (i, j)))
            .map(|(i, j)| {
                let x = (texture.start + i * 9) as f64 + 9.0 * rng.next();
                let y = (j * 9) as f64 + 9.0 * rng.next();
                (x, y, 2.5 + rng.next(), 0.1 + 0.2 * rng.next())
            })
            .collect();
        let clumps = |x: usize, y: usize| {
            bumps
                .iter()
                .filter(|b| (b.0 - x as f64).abs() < 10.0 && (b.1 - y as f64).abs() < 10.0)
                .map(|&(bx, by, s, a)| {
                    let r2 = (bx - x as f64).powi(2) + (by - y as f64).powi(2);
                    a * (-r2 / (2.0 * s * s)).exp()
                })
                .sum::<f64>()
        };
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let inset = depth(x).min(depth(y));
                // The bottom edge fades over 48 px, as a soft frame edge does.
                let fade = (picture.end as f64 - y as f64 + 24.0) / 48.0;
                let hard = depth(x).min(y as f64 - picture.start as f64);
                let mut dd = 0.1 * (hard + 0.5).min(fade).clamp(0.0, 1.0);
                if inset > 0.0 && x >= texture.start {
                    dd += clumps(x, y);
                }
                let base = 12000.0 * 10f64.powf(-dd);
                let shared = rng.normal() * 0.6;
                let i = (y * w + x) * 3;
                for (c, k) in [1.0, 0.8, 0.6].into_iter().enumerate() {
                    let g = (shared + rng.normal() * 0.8) * 100.0;
                    img.data[i + c] = ((base + g) * k).clamp(0.0, 16383.0) as u16;
                }
            }
        }
        let inside: Vec<(usize, usize)> = (250..700)
            .step_by(75)
            .enumerate()
            .flat_map(|(k, at)| {
                let d = picture.start + 40 + (k * 7) % 21;
                [(d, at), (at, d)]
            })
            .collect();
        let edge: Vec<(usize, usize)> = (250..600)
            .step_by(75)
            .enumerate()
            .map(|(k, at)| (at, picture.end - 3 - k % 3))
            .collect();
        let rebate: Vec<(usize, usize)> = (250..700)
            .step_by(75)
            .flat_map(|at| [(75, at), (at, 75)])
            .collect();
        for (k, &(x, y)) in inside.iter().chain(&edge).chain(&rebate).enumerate() {
            let r = 2 + k % 2;
            let r2 = (r * r + r) as isize;
            for dy in -(r as isize)..=r as isize {
                for dx in -(r as isize)..=r as isize {
                    if dx * dx + dy * dy <= r2 {
                        let i = ((y as isize + dy) as usize * w + (x as isize + dx) as usize) * 3;
                        for c in 0..3 {
                            img.data[i + c] /= 6;
                        }
                    }
                }
            }
        }
        let cm = (2.54 / 3200.0) as f32;
        let mid = (picture.start + picture.end) as f32 / 2.0 * cm;
        let half = picture.len() as f32 / 2.0 * cm;
        Framed {
            img,
            film: Film {
                pictures: vec![Picture {
                    center: (mid, mid),
                    half: (half, half),
                    turn: (0.0, 1.0),
                }],
                cm,
                precision: 5.0 * cm,
            },
            inside,
            edge,
            rebate,
            band: picture.end - 63..picture.end,
            rows: picture,
        }
    }

    /// Dust just inside a frame edge is repaired, even within detection's precision of it; dust
    /// in the rebate is dropped, and textured picture along the edge is scored and not kept.
    #[test]
    fn dust_inside_a_frame_edge_is_kept() {
        let f = framed();
        let (_, cands, report, _) = search_in(&f.img, 3200.0, 0.5, &f.film);
        let at = |p: &(usize, usize)| {
            cands
                .iter()
                .find(|c| (c.x - p.0 as f32).abs() <= 3.0 && (c.y - p.1 as f32).abs() <= 3.0)
        };
        let inside = f
            .inside
            .iter()
            .filter(|p| at(p).is_some_and(|c| c.kept))
            .count();
        let edge = f
            .edge
            .iter()
            .filter(|p| at(p).is_some_and(|c| c.kept))
            .count();
        let rebate = f
            .rebate
            .iter()
            .filter(|p| at(p).is_some_and(|c| c.on_edge))
            .count();
        let texture: Vec<&Candidate> = cands
            .iter()
            .filter(|c| f.band.contains(&(c.x as usize)) && f.rows.contains(&(c.y as usize)))
            .collect();
        let texture_scored = texture.iter().filter(|c| !c.on_edge).count();
        let texture_kept = texture.iter().filter(|c| c.kept).count();
        println!(
            "inside {inside}/{}, at the edge {edge}/{}, rebate dropped {rebate}/{}, texture: {} candidates, {texture_scored} scored, {texture_kept} kept; {report:?}",
            f.inside.len(),
            f.edge.len(),
            f.rebate.len(),
            texture.len()
        );
        assert_eq!(inside, f.inside.len());
        assert_eq!(edge, f.edge.len());
        assert_eq!(rebate, f.rebate.len());
        assert!(
            texture_scored >= 5,
            "too little texture reaches scoring to test with"
        );
        assert_eq!(texture_kept, 0);
    }
}
