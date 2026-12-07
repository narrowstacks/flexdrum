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
//! Limitation, like FlexColor's test: small dense details of the picture (on a negative,
//! specular highlights) look like dust.

use crate::density::DensityScale;
use crate::image::Image;
use crate::pipeline::{band_rows, par_fill, par_rows};
use crate::repair::{Mask, state};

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

/// Marks dust (state 8) and scratches (state 2) on linear 14-bit RGB at `dpi`.
///
/// The noise levels come from a central crop and the image is worked on in bands of a fixed
/// size, so the mask of a scan is the same however its render is split up, and memory stays
/// bounded at full resolution. Each stage runs on every core, splitting only where pixels are
/// independent, so the mask is the same on any number of cores.
pub fn detect(linear: &Image, dpi: f64, level: f64) -> Mask {
    let (w, h) = (linear.width, linear.height);
    let mut mask = Mask::new(w, h);
    if w < 8 || h < 8 || dpi <= 0.0 || level <= 0.0 {
        return mask;
    }
    let t = threshold(level);
    let levels = Levels::measure(linear, dpi);
    let m = margin(dpi);
    for y0 in (0..h).step_by(BAND) {
        let y1 = (y0 + BAND).min(h);
        let (c0, c1) = (y0.saturating_sub(m), (y1 + m).min(h));
        let d = density(linear, c0, c1);
        let mut band = Mask::new(w, c1 - c0);
        scratches(&d, w, c1 - c0, dpi, t, &levels, &mut band);
        let rgb = &linear.data[c0 * w * 3..c1 * w * 3];
        specks(&d, rgb, w, c1 - c0, dpi, t, &levels, &mut band);
        mask.data[y0 * w..y1 * w].copy_from_slice(&band.data[(y0 - c0) * w..(y1 - c0) * w]);
    }
    mask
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
}

impl Levels {
    /// Measured on the central `SAMPLE` square (or less) of the scan.
    fn measure(linear: &Image, dpi: f64) -> Levels {
        let (w, h) = (linear.width.min(SAMPLE), linear.height.min(SAMPLE));
        let (x0, y0) = ((linear.width - w) / 2, (linear.height - h) / 2);
        let d: Vec<f32> = density(linear, y0, y0 + h)
            .chunks_exact(linear.width)
            .flat_map(|row| row[x0..x0 + w].to_vec())
            .collect();
        let (smin, smax) = speck_sigmas(dpi);
        let dog = dog_scales(smin, smax)
            .map(|(fine, coarse)| noise(&sub(&gauss(&d, w, h, fine), &gauss(&d, w, h, coarse), w)))
            .collect();
        let excess = noise(&excess(&d, w, h, smax));
        let raw = [true, false].map(|vertical| ridge(&d, w, h, vertical));
        let ridge = [0, 1].map(|i| noise(&raw[i]));
        let along = [0, 1].map(|i| noise(&along(&raw[i], w, h, ridge[i], dpi, i == 0)));
        Levels {
            dog,
            excess,
            ridge,
            along,
        }
    }
}

/// Mean density of the three channels, rows `y0..y1`.
fn density(linear: &Image, y0: usize, y1: usize) -> Vec<f32> {
    let lut = SCALE.lut();
    let d = |v: u16| lut[usize::from(v.min(16383))];
    par_fill(linear.width, y1 - y0, |y, row| {
        for (o, p) in row.iter_mut().zip(linear.row(y0 + y).as_chunks::<3>().0) {
            *o = (d(p[0]) + d(p[1]) + d(p[2])) / 3.0;
        }
    })
}

/// `a - b`, rows `w` wide.
fn sub(a: &[f32], b: &[f32], w: usize) -> Vec<f32> {
    par_fill(w, a.len() / w.max(1), |y, row| {
        for ((o, a), b) in row.iter_mut().zip(&a[y * w..]).zip(&b[y * w..]) {
            *o = a - b;
        }
    })
}

/// `f` of each sample of `v`, rows `w` wide.
fn map(v: &[f32], w: usize, f: impl Fn(f32) -> f32 + Sync) -> Vec<f32> {
    par_fill(w, v.len() / w.max(1), |y, row| {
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
fn excess(d: &[f32], w: usize, h: usize, smax: f32) -> Vec<f32> {
    sub(d, &gauss(d, w, h, background_sigma(smax)), w)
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
    if s.is_empty() {
        return 1e-4;
    }
    let mid = s.len() / 2;
    let med = *s.select_nth_unstable_by(mid, f32::total_cmp).1;
    let mut dev: Vec<f32> = s.iter().map(|x| (x - med).abs()).collect();
    let mad = *dev.select_nth_unstable_by(mid, f32::total_cmp).1;
    (mad * 1.4826).max(1e-4)
}

/// Widths of three box blurs that together approximate a Gaussian of `sigma`.
fn boxes(sigma: f32) -> [usize; 3] {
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

/// Box blur of width `2r + 1` along rows (`horizontal`) or columns, edges clamped. Rows (or
/// columns) are split across cores; each is summed in the same order as on one.
fn box_pass(src: &[f32], w: usize, h: usize, r: usize, horizontal: bool) -> Vec<f32> {
    if r == 0 {
        return src.to_vec();
    }
    let norm = 1.0 / (2 * r + 1) as f32;
    let r = r as isize;
    if horizontal {
        return par_fill(w, h, |y, out| {
            let line = &src[y * w..(y + 1) * w];
            let get = |i: isize| line[i.clamp(0, w as isize - 1) as usize];
            let mut acc: f32 = (-r..=r).map(get).sum();
            for (i, o) in out.iter_mut().enumerate() {
                *o = acc * norm;
                acc += get(i as isize + r + 1) - get(i as isize - r);
            }
        });
    }
    // Columns, in strips of `cols` (bands of the transposed image), each strip running down the
    // rows with one sum per column.
    let mut out = vec![0f32; src.len()];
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
    if strips.len() == 1 {
        column(0, strips.pop().unwrap_or_default());
    } else {
        std::thread::scope(|s| {
            for (k, rows) in strips.into_iter().enumerate() {
                let column = &column;
                s.spawn(move || column(k * cols, rows));
            }
        });
    }
    out
}

fn gauss(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let mut v = src.to_vec();
    for b in boxes(sigma) {
        let r = (b - 1) / 2;
        v = box_pass(&v, w, h, r, true);
        v = box_pass(&v, w, h, r, false);
    }
    v
}

/// Seeds above `t` noise units at any scale. A speck is the seed's connected pixels that are
/// denser than the background (a Gaussian wider than the largest speck) by more than three times the
/// grain, plus a one pixel ring for its soft edge. Specks bigger than the largest dust are
/// dropped, and so are pixels already marked as scratches.
#[allow(clippy::too_many_arguments)]
fn specks(
    d: &[f32],
    rgb: &[u16],
    w: usize,
    h: usize,
    dpi: f64,
    t: f32,
    levels: &Levels,
    mask: &mut Mask,
) {
    let k = px_per_um(dpi);
    let (smin, smax) = speck_sigmas(dpi);
    let mut z = vec![0f32; w * h];
    let mut fine = gauss(d, w, h, smin);
    for ((_, sc), n) in dog_scales(smin, smax).zip(&levels.dog) {
        let coarse = gauss(d, w, h, sc);
        // Clamped edges bias a blur within about three sigmas of the border; that scale does
        // not look there.
        let b = ((sc * 3.0).ceil() as usize).min(w / 2).min(h / 2);
        par_rows(&mut z, w, band_rows(w, h), |y0, band| {
            for (y, z) in (y0..).zip(band.chunks_exact_mut(w)) {
                if y < b || y >= h - b {
                    continue;
                }
                let (fine, coarse) = (&fine[y * w..], &coarse[y * w..]);
                for x in b..w - b {
                    z[x] = z[x].max((fine[x] - coarse[x]) / n);
                }
            }
        });
        fine = coarse;
    }
    let excess = excess(d, w, h, smax);
    let n = levels.excess;
    // Seeds keep their place even when the pixel itself is barely above the grain.
    let ext = par_fill(w, h, |y, row| {
        for ((o, &e), &z) in row.iter_mut().zip(&excess[y * w..]).zip(&z[y * w..]) {
            *o = if z > t && e > min_excess(t) {
                f32::MAX
            } else {
                e / n
            };
        }
    });
    let max_area =
        (std::f64::consts::PI * (SPECK_MAX_UM * k / 2.0).powi(2) * 2.0).max(9.0) as usize;
    let mut speck = vec![false; w * h];
    let reach = speck_reach(dpi);
    for comp in components(&ext, w, h, f32::MAX / 2.0, 3.0) {
        // Dense picture areas (on a negative, the highlights) connect into regions far bigger
        // than any speck.
        let (x0, x1, y0, y1) = comp.iter().fold((w, 0, h, 0), |(a, b, c, d), &i| {
            (a.min(i % w), b.max(i % w), c.min(i / w), d.max(i / w))
        });
        if comp.len() <= max_area
            && x1 - x0 < 2 * reach
            && y1 - y0 < 2 * reach
            && isolated(d, rgb, w, h, &comp, n, t)
        {
            for i in comp {
                speck[i] = true;
            }
        }
    }
    par_rows(&mut mask.data, w, band_rows(w, h), |y0, band| {
        for (y, row) in (y0..).zip(band.chunks_exact_mut(w)) {
            for (x, m) in row.iter_mut().enumerate() {
                let ring = (y.saturating_sub(1)..(y + 2).min(h))
                    .any(|yy| (x.saturating_sub(1)..(x + 2).min(w)).any(|xx| speck[yy * w + xx]));
                if ring && *m == state::CLEAN {
                    *m = state::DUST;
                }
            }
        }
    });
}

/// Whether a candidate speck is denser than the film all around it: its densest pixel stands
/// out against the densest of eight small patches just outside it (in every direction), by
/// [`min_excess`] and by four times the grain, and it is about as much denser in each channel as
/// in the others (dust is opaque, so neutral). Picture detail (hair, an eye, a wire) continues
/// in some direction, and is often colored; dust on the film is neither.
fn isolated(
    d: &[f32],
    rgb: &[u16],
    w: usize,
    h: usize,
    comp: &[usize],
    grain: f32,
    t: f32,
) -> bool {
    let top = comp.iter().copied().max_by(|&a, &b| d[a].total_cmp(&d[b]));
    let Some(top) = top else { return false };
    let peak = d[top];
    let (sx, sy) = comp
        .iter()
        .fold((0usize, 0usize), |(a, b), &i| (a + i % w, b + i / w));
    let (cx, cy) = ((sx / comp.len()) as isize, (sy / comp.len()) as isize);
    let r = ((comp.len() as f32 / std::f32::consts::PI).sqrt() + 3.0).round() as isize;
    let patch = |x: isize, y: isize| {
        let mut s = 0.0;
        for yy in y - 1..=y + 1 {
            for xx in x - 1..=x + 1 {
                let (xx, yy) = (xx.clamp(0, w as isize - 1), yy.clamp(0, h as isize - 1));
                s += d[yy as usize * w + xx as usize];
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
        return false;
    }
    // Per channel: the speck's densest pixel against the mean of the eight spots.
    let dens = |i: usize, c: usize| SCALE.density(f32::from(rgb[i * 3 + c]));
    let at = |dx: isize, dy: isize| {
        let x = (cx + dx).clamp(0, w as isize - 1) as usize;
        let y = (cy + dy).clamp(0, h as isize - 1) as usize;
        y * w + x
    };
    let excess = [0, 1, 2].map(|c| {
        let ring = spots
            .iter()
            .map(|&(dx, dy)| dens(at(dx, dy), c))
            .sum::<f32>()
            / 8.0;
        dens(top, c) - ring
    });
    let mean = excess.iter().sum::<f32>() / 3.0;
    excess.iter().all(|&e| e >= 0.4 * mean)
}

/// Connected regions (8-neighbors) of pixels above `lo` that contain a pixel above `hi`.
fn components(z: &[f32], w: usize, h: usize, hi: f32, lo: f32) -> Vec<Vec<usize>> {
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    for start in 0..w * h {
        if seen[start] || z[start] <= hi {
            continue;
        }
        let mut comp = vec![start];
        seen[start] = true;
        let mut next = 0;
        while next < comp.len() {
            let i = comp[next];
            next += 1;
            let (x, y) = (i % w, i / w);
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    let j = yy * w + xx;
                    if !seen[j] && z[j] > lo {
                        seen[j] = true;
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
fn ridge(d: &[f32], w: usize, h: usize, vertical: bool) -> Vec<f32> {
    par_fill(w, h, |y, row| {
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
fn along(ridge: &[f32], w: usize, h: usize, noise: f32, dpi: f64, vertical: bool) -> Vec<f32> {
    let c = 3.0 * noise;
    box_pass(
        &map(ridge, w, |v| v.clamp(-c, c)),
        w,
        h,
        line_len(dpi) / 2,
        !vertical,
    )
}

/// Thin dense lines along rows or columns, at least about a millimetre long.
fn scratches(d: &[f32], w: usize, h: usize, dpi: f64, t: f32, levels: &Levels, mask: &mut Mask) {
    let len = line_len(dpi);
    for (i, vertical) in [true, false].into_iter().enumerate() {
        let ridge = ridge(d, w, h, vertical);
        let n = levels.along[i];
        let z = map(
            &along(&ridge, w, h, levels.ridge[i], dpi, vertical),
            w,
            |v| v / n,
        );
        for comp in components(&z, w, h, t, t * 0.6) {
            let (mut lo, mut hi) = (usize::MAX, 0);
            for &i in &comp {
                let p = if vertical { i / w } else { i % w };
                lo = lo.min(p);
                hi = hi.max(p);
            }
            let extent = hi - lo + 1;
            // A line: long along its direction and only a few pixels across on average.
            if extent >= len && comp.len() <= extent * 4 {
                for i in comp {
                    // Only the dense core: the box average smears the line along its length.
                    if ridge[i] > 0.0 && mask.data[i] == state::CLEAN {
                        mask.data[i] = state::SCRATCH;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repair::tests::{add_specks, grainy, speck_layout};
    use crate::repair::{self, Params};

    #[test]
    fn box_widths_approximate_the_gaussian() {
        for sigma in [0.6f32, 1.0, 2.5, 8.0] {
            let b = boxes(sigma);
            let var: f32 = b.iter().map(|&w| ((w * w) as f32 - 1.0) / 12.0).sum();
            assert!((var.sqrt() - sigma).abs() < 0.6, "sigma {sigma}: {b:?}");
        }
    }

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
}
