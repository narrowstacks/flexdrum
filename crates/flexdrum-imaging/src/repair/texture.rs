//! Texture fill (#203): heals each defect from a nearby piece of clean film, like a healing
//! brush, instead of FlexColor's interpolation along rows and columns.
//!
//! A defect (a connected group of marked pixels) longer than [`PIECE`] is cut across its main
//! axis into pieces, so a long scratch or hair is healed a stretch at a time and follows the
//! picture along it. For each piece the search tries offsets around it and keeps the one whose
//! ring of clean pixels best matches the piece's own ring (on the square root of the linear data,
//! so shadows count as well as highlights), with a mild preference for near sources. The piece
//! then gets the source's pixels, grain included, plus a smooth correction: the harmonic
//! (membrane) interpolation of the ring's difference to the source's ring, smoothed so it does
//! not carry single grains across. Structure that crosses the defect comes from a source that
//! matches it; grain comes from real film at about the same density.
//!
//! Every piece reads only unmarked pixels of the scan, so pieces are independent: they run on
//! every core and the result does not depend on the order or the number of cores. A piece with
//! no usable source (in a crowd of marks) is filled last, from its filled or clean neighbors.

use std::borrow::Cow;

use super::fill_cache::{self, FillCache, Healed, PixelBox};
use super::{Marks, to_work};
use crate::helpers::Pages;
use crate::image::Image;

/// Longest stretch of a defect healed from one source, pixels along the defect.
const PIECE: usize = 32;
/// Width of the ring of clean pixels matched around a piece.
const RING: usize = 3;
/// Radius of the window the ring's differences are smoothed over at the piece's edge.
const SMOOTH: usize = 2;
/// Offsets tried per axis in the coarse search.
const STEPS: usize = 8;
/// How far neighboring pieces of a long defect overlap each way; the overlap blends them.
const OVERLAP: f64 = 4.0;

/// Marked pixels healed from one source: slots in `marks.at`, and each pixel's weight where
/// it overlaps a neighboring piece.
struct Piece {
    slots: Vec<usize>,
    weight: Vec<f32>,
}

/// The pixels the fill writes, in raster order, and their values in the 16-bit working scale:
/// every marked pixel of `marks`, and the pixels around a scratch (see [`widen`]).
/// Heals kept in `cache` are reused where what their search read is unchanged.
pub(super) fn fill(
    linear: &Image,
    marks: &Marks,
    cache: Option<&FillCache>,
) -> (Vec<usize>, Vec<[u16; 3]>) {
    if let Some(c) = cache {
        c.begin_texture((marks.width, marks.height));
    }
    if marks.at.is_empty() {
        if let Some(c) = cache {
            c.keep_pieces(Default::default(), Vec::new());
        }
        return (Vec::new(), Vec::new());
    }
    let wide = widen(marks);
    let marks = &*wide;
    let at = &marks.at;
    let pieces = pieces(marks);
    let healed = flexdrum_pool::map(&pieces, |piece| {
        let pos: Vec<usize> = piece.slots.iter().map(|&k| at[k]).collect();
        if let Some(px) = cache.and_then(|c| c.healed(&pos, marks)) {
            return (px, Err(fill_cache::hash(&pos, &[])));
        }
        let (px, reads) = heal(linear, marks, &piece.slots);
        let made = Healed {
            seen: fill_cache::seen(marks, reads),
            at: pos,
            reads,
            px: px.clone(),
        };
        (px, Ok(made))
    });
    let mut used = std::collections::HashSet::new();
    let mut made = Vec::new();
    let healed: Vec<_> = healed
        .into_iter()
        .map(|(px, kept)| {
            match kept {
                Ok(m) => made.push(m),
                Err(key) => {
                    used.insert(key);
                }
            }
            px
        })
        .collect();
    if let Some(c) = cache {
        c.keep_pieces(used, made);
    }
    // In pages of its own, so its memory goes back to the system once used (#186).
    let mut sum = Pages::<[f32; 4]>::zeroed(at.len());
    for (piece, px) in pieces.iter().zip(healed) {
        if let Some(px) = px {
            for ((&k, &wt), v) in piece.slots.iter().zip(&piece.weight).zip(px) {
                let s = &mut sum[k];
                (0..3).for_each(|c| s[c] += wt * f32::from(v[c]));
                s[3] += wt;
            }
        }
    }
    let mut out: Vec<Option<[u16; 3]>> = sum
        .iter()
        .map(|s| (s[3] > 0.0).then(|| [0, 1, 2].map(|c| (s[c] / s[3]).round() as u16)))
        .collect();
    drop(sum);
    peel(linear, marks, &mut out);
    let px = out
        .into_iter()
        .map(|v| v.expect("peeling fills every pixel"))
        .collect();
    let at = match wide {
        Cow::Borrowed(m) => m.at.clone(),
        Cow::Owned(m) => m.at,
    };
    (at, px)
}

/// `marks` with the pixels around each scratch mark: a scratch's soft shoulders are just
/// outside what Auto marks, and left alone they draw faint lines along the fill. With no scratch
/// marked, `marks` itself rather than a second copy of its bits.
fn widen(marks: &Marks) -> Cow<'_, Marks> {
    let (w, h) = (marks.width, marks.height);
    let mut add: Vec<usize> = Vec::new();
    for (&i, &s) in marks.at.iter().zip(&marks.states) {
        if s != super::state::SCRATCH {
            continue;
        }
        let (x, y) = (i % w, i / w);
        for yy in y.saturating_sub(1)..(y + 2).min(h) {
            for xx in x.saturating_sub(1)..(x + 2).min(w) {
                let j = yy * w + xx;
                if marks.clean(j) {
                    add.push(j);
                }
            }
        }
    }
    if add.is_empty() {
        return Cow::Borrowed(marks);
    }
    add.sort_unstable();
    add.dedup();
    let mut all: Vec<(usize, u8)> = marks
        .at
        .iter()
        .copied()
        .zip(marks.states.iter().copied())
        .chain(add.into_iter().map(|i| (i, super::state::SCRATCH)))
        .collect();
    all.sort_unstable_by_key(|&(i, _)| i);
    let (at, states) = all.into_iter().unzip();
    Cow::Owned(Marks::from_sorted(w, h, at, states))
}

/// Disjoint-set forest over `n` items.
pub(super) struct Sets(Vec<u32>);

impl Sets {
    pub(super) fn new(n: usize) -> Sets {
        Sets((0..n as u32).collect())
    }

    pub(super) fn find(&mut self, mut a: usize) -> usize {
        while self.0[a] as usize != a {
            let up = self.0[self.0[a] as usize];
            self.0[a] = up;
            a = up as usize;
        }
        a
    }

    pub(super) fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        // The smaller root wins, so a group's root is its first item.
        if a < b {
            self.0[b] = a as u32;
        } else if b < a {
            self.0[a] = b as u32;
        }
    }

    /// Groups of items joined, each in item order, ordered by first item.
    pub(super) fn groups(mut self) -> Vec<Vec<usize>> {
        let n = self.0.len();
        let mut id = vec![u32::MAX; n];
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for k in 0..n {
            let r = self.find(k);
            if id[r] == u32::MAX {
                id[r] = groups.len() as u32;
                groups.push(Vec::new());
            }
            groups[id[r] as usize].push(k);
        }
        groups
    }
}

/// The 8-connected groups of marked pixels: slots in `marks.at`, each group in raster order,
/// ordered by first pixel.
fn components(marks: &Marks) -> Vec<Vec<usize>> {
    let (w, at) = (marks.width, &marks.at);
    let slot = |i: usize| at.binary_search(&i).ok();
    let mut sets = Sets::new(at.len());
    for (k, &i) in at.iter().enumerate() {
        let (x, y) = (i % w, i / w);
        if x > 0 && !marks.clean(i - 1) {
            sets.union(k, k - 1);
        }
        if y > 0 {
            for xx in x.saturating_sub(1)..(x + 2).min(w) {
                if let Some(j) = slot((y - 1) * w + xx) {
                    sets.union(k, j);
                }
            }
        }
    }
    sets.groups()
}

/// The pieces healed one at a time: groups of 8-connected marked pixels (slots in `marks.at`),
/// those longer than [`PIECE`] cut across their main axis.
fn pieces(marks: &Marks) -> Vec<Piece> {
    let mut out = Vec::new();
    for group in components(marks) {
        split(marks, group, &mut out);
    }
    out
}

/// Cuts a group of marked pixels into pieces of at most about [`PIECE`] along its main axis,
/// each piece 8-connected. Neighboring pieces overlap by [`OVERLAP`] each way, weighted down
/// toward their ends, so the seam between two sources is a blend.
fn split(marks: &Marks, group: Vec<usize>, out: &mut Vec<Piece>) {
    let w = marks.width;
    let xy = |k: usize| ((marks.at[k] % w) as f64, (marks.at[k] / w) as f64);
    let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for &k in &group {
        let (x, y) = xy(k);
        (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
    }
    if (x1 - x0).max(y1 - y0) < PIECE as f64 {
        let weight = vec![1.0; group.len()];
        out.push(Piece {
            slots: group,
            weight,
        });
        return;
    }
    let n = group.len() as f64;
    let (mx, my) = group.iter().fold((0.0, 0.0), |(a, b), &k| {
        let (x, y) = xy(k);
        (a + x / n, b + y / n)
    });
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for &k in &group {
        let (x, y) = xy(k);
        sxx += (x - mx) * (x - mx);
        syy += (y - my) * (y - my);
        sxy += (x - mx) * (y - my);
    }
    // The main axis: the covariance's larger eigenvector, found without trigonometry (whose
    // last bits differ between platforms; square roots do not).
    let half = (sxx - syy) / 2.0;
    let big = (sxx + syy) / 2.0 + (half * half + sxy * sxy).sqrt();
    let (ax, ay) = if sxx >= syy {
        (big - syy, sxy)
    } else {
        (sxy, big - sxx)
    };
    let norm = (ax * ax + ay * ay).sqrt().max(1e-12);
    let (c, s) = (ax / norm, ay / norm);
    let t: Vec<f64> = group
        .iter()
        .map(|&k| {
            let (x, y) = xy(k);
            (x - mx) * c + (y - my) * s
        })
        .collect();
    let (t0, t1) = t
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    let bins = ((t1 - t0 + 1.0) / PIECE as f64).ceil().max(1.0) as usize;
    let len = (t1 - t0 + 1.0) / bins as f64;
    let pos = |i: usize| group.binary_search_by_key(&i, |&k| marks.at[k]).ok();
    for b in 0..bins {
        let (lo, hi) = (
            t0 + b as f64 * len - OVERLAP,
            t0 + (b + 1) as f64 * len + OVERLAP,
        );
        let inside = |a: usize| t[a] >= lo && t[a] < hi;
        let members: Vec<usize> = (0..group.len()).filter(|&a| inside(a)).collect();
        // 8-connected parts of the bin.
        let mut sets = Sets::new(members.len());
        let local = |a: usize| members.binary_search(&a).ok();
        for (m, &a) in members.iter().enumerate() {
            let i = marks.at[group[a]];
            let (x, y) = (i % w, i / w);
            let mut near = |j: usize| {
                if let Some(n) = pos(j).and_then(local) {
                    sets.union(m, n);
                }
            };
            if x > 0 {
                near(i - 1);
            }
            if y > 0 {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    near((y - 1) * w + xx);
                }
            }
        }
        for part in sets.groups() {
            let slots = part.iter().map(|&m| group[members[m]]).collect();
            let weight = part
                .iter()
                .map(|&m| {
                    let v = t[members[m]];
                    ((v - lo).min(hi - v) + 0.5).min(2.0 * OVERLAP) as f32
                })
                .collect();
            out.push(Piece { slots, weight });
        }
    }
}

/// A rectangle of the scan around a piece, for quick lookups by position.
struct Grid {
    x0: isize,
    y0: isize,
    w: usize,
    h: usize,
    /// 0 outside the piece's reach, 1 in the ring (clean), 2 in the piece, 3 marked but not in
    /// the piece.
    kind: Vec<u8>,
}

impl Grid {
    fn at(&self, x: isize, y: isize) -> Option<usize> {
        let (u, v) = (x - self.x0, y - self.y0);
        (u >= 0 && v >= 0 && (u as usize) < self.w && (v as usize) < self.h)
            .then(|| v as usize * self.w + u as usize)
    }

    fn kind(&self, x: isize, y: isize) -> u8 {
        self.at(x, y).map_or(0, |g| self.kind[g])
    }
}

const RINGED: u8 = 1;
const PIECE_PX: u8 = 2;
const OTHER: u8 = 3;

/// The fill of one piece (slots `piece`), None when no source fits, and the box of the scan
/// whose marks it read (where the search looked): the fill is the same while they are.
fn heal(linear: &Image, marks: &Marks, piece: &[usize]) -> (Option<Vec<[u16; 3]>>, PixelBox) {
    let (w, h) = (linear.width as isize, linear.height as isize);
    let pos = |k: usize| {
        let i = marks.at[k];
        ((i % linear.width) as isize, (i / linear.width) as isize)
    };
    let px: Vec<(isize, isize)> = piece.iter().map(|&k| pos(k)).collect();
    let (mut bx0, mut bx1, mut by0, mut by1) = (isize::MAX, isize::MIN, isize::MAX, isize::MIN);
    for &(x, y) in &px {
        (bx0, bx1, by0, by1) = (bx0.min(x), bx1.max(x), by0.min(y), by1.max(y));
    }
    let m = (RING + SMOOTH) as isize;
    let mut grid = Grid {
        x0: bx0 - m,
        y0: by0 - m,
        w: (bx1 - bx0 + 1 + 2 * m) as usize,
        h: (by1 - by0 + 1 + 2 * m) as usize,
        kind: Vec::new(),
    };
    grid.kind = vec![0; grid.w * grid.h];
    let clean = |x: isize, y: isize| {
        x >= 0 && y >= 0 && x < w && y < h && marks.clean((y * w + x) as usize)
    };
    for &(x, y) in &px {
        let g = grid.at(x, y).expect("in the grid");
        grid.kind[g] = PIECE_PX;
    }
    // The ring: clean pixels within RING of the piece; marked ones near it are another piece's.
    let r = RING as isize;
    let mut ring = Vec::new();
    for &(x, y) in &px {
        for yy in y - r..=y + r {
            for xx in x - r..=x + r {
                let g = grid.at(xx, yy).expect("in the grid");
                if grid.kind[g] != 0 {
                    continue;
                }
                if clean(xx, yy) {
                    grid.kind[g] = RINGED;
                    ring.push((xx, yy));
                } else if xx >= 0 && yy >= 0 && xx < w && yy < h {
                    grid.kind[g] = OTHER;
                }
            }
        }
    }
    // The box around the piece, `d` pixels more each way, within the scan.
    let boxed = |d: isize| -> PixelBox {
        let clamp = |v: isize, hi: isize| v.clamp(0, hi) as usize;
        (
            clamp(bx0 - d, w),
            clamp(by0 - d, h),
            clamp(bx1 + d + 1, w),
            clamp(by1 + d + 1, h),
        )
    };
    if ring.is_empty() {
        return (None, boxed(r));
    }
    ring.sort_unstable_by_key(|&(x, y)| (y, x));

    let data = &linear.data;
    let lin = |x: isize, y: isize, c: usize| data[(y * w + x) as usize * 3 + c];
    let root = |x: isize, y: isize| [0, 1, 2].map(|c| SQRT[usize::from(lin(x, y, c).min(16383))]);
    let ring_v: Vec<[f32; 3]> = ring.iter().map(|&(x, y)| root(x, y)).collect();

    // Offsets whose source piece is clean, in the scan and away from the piece and its ring
    // (so the fill does not repeat the grain right beside it), scored on the ring.
    let ext = (bx1 - bx0).max(by1 - by0) as usize + 1;
    // `sub` scores every `sub`th ring pixel only, for the coarse search.
    let score = |dx: isize, dy: isize, best: f32, sub: usize| -> Option<f32> {
        if bx0 + dx - r < 0 || by0 + dy - r < 0 || bx1 + dx + r >= w || by1 + dy + r >= h {
            return None;
        }
        for &(x, y) in &px {
            let (sx, sy) = (x + dx, y + dy);
            if !clean(sx, sy) || matches!(grid.kind(sx, sy), PIECE_PX | RINGED) {
                return None;
            }
        }
        let dist = ((dx * dx + dy * dy) as f32).sqrt();
        let weight = 1.0 + 0.5 * dist / (3 * ext.max(4)) as f32;
        let count = ring.len().div_ceil(sub);
        let limit = best / weight * count as f32;
        let (mut sum, mut n) = (0f32, 0usize);
        for (&(x, y), v) in ring.iter().zip(&ring_v).step_by(sub) {
            let (sx, sy) = (x + dx, y + dy);
            if !clean(sx, sy) {
                continue;
            }
            let s = root(sx, sy);
            sum += (0..3).map(|c| (v[c] - s[c]) * (v[c] - s[c])).sum::<f32>();
            n += 1;
            if sum > limit {
                return None;
            }
        }
        (n * 4 >= count * 3).then_some(sum / n as f32 * weight)
    };
    let try_at = |dx: isize, dy: isize, sub: usize, best: &mut Option<(f32, isize, isize)>| {
        let b = best.map_or(f32::MAX, |b| b.0);
        if let Some(s) = score(dx, dy, b, sub)
            && s < b
        {
            *best = Some((s, dx, dy));
        }
    };
    // Coarse on a grid over half the ring, then every offset around the best on all of it.
    let mut found = None;
    let mut reach = (3 * ext).clamp(12, 1024);
    // The farthest offset tried: the search reads the marks of the piece and its ring moved by it.
    let mut tried = 0;
    for _ in 0..2 {
        let step = (reach / STEPS).max(1) as isize;
        let reach_i = reach as isize / step * step;
        let mut coarse = None;
        for dy in (-reach_i..=reach_i).step_by(step as usize) {
            for dx in (-reach_i..=reach_i).step_by(step as usize) {
                try_at(dx, dy, 2, &mut coarse);
            }
        }
        tried = tried.max(reach_i);
        if let Some((_, cx, cy)) = coarse {
            let fine = step.max(2);
            tried = tried.max(reach_i + fine);
            for dy in cy - fine + 1..cy + fine {
                for dx in cx - fine + 1..cx + fine {
                    try_at(dx, dy, 1, &mut found);
                }
            }
            break;
        }
        reach *= 4;
    }
    let reads = boxed(tried + r);
    let Some((_, dx, dy)) = found else {
        return (None, reads);
    };

    // The ring's difference to the source, in the working scale.
    let work = |x: isize, y: isize| [0, 1, 2].map(|c| f32::from(to_work(lin(x, y, c))));
    let mut diff: Vec<Option<[f32; 3]>> = vec![None; grid.w * grid.h];
    for &(x, y) in &ring {
        if clean(x + dx, y + dy) {
            let (a, b) = (work(x, y), work(x + dx, y + dy));
            diff[grid.at(x, y).expect("in the grid")] = Some([0, 1, 2].map(|c| a[c] - b[c]));
        }
    }
    // Boundary values: at each clean 4-neighbor of the piece, the mean difference over the
    // clean pixels touching the piece near it. Only those: a defect's soft edge outside the
    // marks would otherwise pull the fill's edge toward the film farther out, drawing a contour.
    let sm = SMOOTH as isize;
    let mut touches = vec![false; grid.w * grid.h];
    for &(x, y) in &px {
        for yy in y - 1..=y + 1 {
            for xx in x - 1..=x + 1 {
                let g = grid.at(xx, yy).expect("in the grid");
                touches[g] = grid.kind[g] == RINGED;
            }
        }
    }
    let mut edge: Vec<Option<[f32; 3]>> = vec![None; grid.w * grid.h];
    let mut mean = [0f32; 3];
    let mut edges = 0usize;
    for &(x, y) in &px {
        for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
            let Some(g) = grid.at(nx, ny) else { continue };
            if grid.kind[g] != RINGED || edge[g].is_some() {
                continue;
            }
            let (mut s, mut n) = ([0f32; 3], 0usize);
            for yy in ny - sm..=ny + sm {
                for xx in nx - sm..=nx + sm {
                    if let Some(d) = grid
                        .at(xx, yy)
                        .filter(|&g| touches[g])
                        .and_then(|g| diff[g])
                    {
                        (0..3).for_each(|c| s[c] += d[c]);
                        n += 1;
                    }
                }
            }
            if n > 0 {
                let v = s.map(|v| v / n as f32);
                (0..3).for_each(|c| mean[c] += v[c]);
                edges += 1;
                edge[g] = Some(v);
            }
        }
    }
    if edges > 0 {
        mean = mean.map(|v| v / edges as f32);
    }

    // The correction: harmonic inside the piece, the boundary values at its clean edge, no flux
    // across marked pixels of other pieces. Successive over-relaxation, in a fixed order.
    let cells: Vec<usize> = px
        .iter()
        .map(|&(x, y)| grid.at(x, y).expect("in the grid"))
        .collect();
    let mut corr: Vec<[f32; 3]> = vec![mean; grid.w * grid.h];
    let omega = 2.0 / (1.0 + std::f32::consts::PI / (ext as f32 + 1.0));
    let gw = grid.w;
    for _ in 0..(4 * ext + 20).min(2000) {
        let mut change = 0f32;
        for &g in &cells {
            let (mut s, mut n) = ([0f32; 3], 0f32);
            for nb in [g - 1, g + 1, g - gw, g + gw] {
                let v = match grid.kind[nb] {
                    PIECE_PX => Some(corr[nb]),
                    _ => edge[nb],
                };
                if let Some(v) = v {
                    (0..3).for_each(|c| s[c] += v[c]);
                    n += 1.0;
                }
            }
            if n > 0.0 {
                for c in 0..3 {
                    let d = omega * (s[c] / n - corr[g][c]);
                    corr[g][c] += d;
                    change = change.max(d.abs());
                }
            }
        }
        if change < 0.05 {
            break;
        }
    }
    let healed = px
        .iter()
        .zip(&cells)
        .map(|(&(x, y), &g)| {
            let s = work(x + dx, y + dy);
            [0, 1, 2].map(|c| (s[c] + corr[g][c]).round().clamp(0.0, 65535.0) as u16)
        })
        .collect();
    (Some(healed), reads)
}

/// Square roots of the 14-bit values, the scale sources are matched on.
static SQRT: std::sync::LazyLock<Vec<f32>> =
    std::sync::LazyLock::new(|| (0..16384).map(|v| (v as f32).sqrt()).collect());

/// Fills what no piece healed, from the mean of its clean or filled 8-neighbors, in rounds
/// (each reading only the rounds before it) until none is left.
fn peel(linear: &Image, marks: &Marks, out: &mut [Option<[u16; 3]>]) {
    let (w, h) = (linear.width, linear.height);
    let slot = |i: usize| marks.at.binary_search(&i).ok();
    loop {
        let todo: Vec<usize> = (0..out.len()).filter(|&k| out[k].is_none()).collect();
        if todo.is_empty() {
            return;
        }
        let mut set = Vec::new();
        for &k in &todo {
            let i = marks.at[k];
            let (x, y) = (i % w, i / w);
            let (mut s, mut n) = ([0u32; 3], 0u32);
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    let j = yy * w + xx;
                    let v = if marks.clean(j) {
                        let d = &linear.data[j * 3..j * 3 + 3];
                        Some([d[0], d[1], d[2]].map(to_work))
                    } else {
                        slot(j).and_then(|s| out[s])
                    };
                    if let Some(v) = v {
                        (0..3).for_each(|c| s[c] += u32::from(v[c]));
                        n += 1;
                    }
                }
            }
            if n > 0 {
                set.push((k, s.map(|v| ((v + n / 2) / n) as u16)));
            }
        }
        if set.is_empty() {
            // Nothing clean anywhere near: leave the scan as it is.
            for k in todo {
                let d = &linear.data[marks.at[k] * 3..marks.at[k] * 3 + 3];
                out[k] = Some([d[0], d[1], d[2]].map(to_work));
            }
            return;
        }
        for (k, v) in set {
            out[k] = Some(v);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::tests::Rng;
    use super::super::{Fill, Mask, Params, apply, state};
    use crate::image::Image;

    /// Film-like test picture, linear 14-bit: a gradient, a vertical step edge, diagonal stripes
    /// on the right half, and grain about two pixels across whose strength follows the density.
    pub(crate) fn textured(w: usize, h: usize, seed: u64) -> Image {
        let mut rng = Rng::new(seed);
        let noise: Vec<[f64; 3]> = (0..w * h)
            .map(|_| {
                let shared = rng.normal() * 0.7;
                [0, 1, 2].map(|_| shared + rng.normal() * 0.7)
            })
            .collect();
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let mut base = 4000.0 + 3000.0 * x as f64 / w as f64 + 1000.0 * y as f64 / h as f64;
                if x >= w / 2 {
                    base += 2500.0 + 900.0 * ((x + y) as f64 * std::f64::consts::TAU / 23.0).sin();
                }
                let i = (y * w + x) * 3;
                for (c, k) in [1.0, 0.8, 0.6].into_iter().enumerate() {
                    let mut g = 0.0;
                    for yy in y.saturating_sub(1)..(y + 2).min(h) {
                        for xx in x.saturating_sub(1)..(x + 2).min(w) {
                            g += noise[yy * w + xx][c];
                        }
                    }
                    let v = (base + g / 3.0 * 90.0 * (base / 6000.0).sqrt()) * k;
                    img.data[i + c] = v.clamp(0.0, 16383.0) as u16;
                }
            }
        }
        img
    }

    /// Ways a defect is laid on [`textured`]: discs, short and long scratches, a hair crossing
    /// the edge and the stripes, and a brushed blob.
    pub(crate) fn defects(w: usize, h: usize) -> Vec<(&'static str, Vec<usize>)> {
        let disc = |cx: usize, cy: usize, r: usize| -> Vec<usize> {
            let mut v = Vec::new();
            for y in cy - r..=cy + r {
                for x in cx - r..=cx + r {
                    let (dx, dy) = (x as isize - cx as isize, y as isize - cy as isize);
                    if dx * dx + dy * dy <= (r * r + r) as isize {
                        v.push(y * w + x);
                    }
                }
            }
            v
        };
        let line = |x0: f64, y0: f64, x1: f64, y1: f64, half: f64| -> Vec<usize> {
            let mut v = Vec::new();
            let (dx, dy) = (x1 - x0, y1 - y0);
            let len2 = dx * dx + dy * dy;
            for y in 0..h {
                for x in 0..w {
                    let (px, py) = (x as f64 - x0, y as f64 - y0);
                    let t = ((px * dx + py * dy) / len2).clamp(0.0, 1.0);
                    let (ex, ey) = (px - t * dx, py - t * dy);
                    if ex * ex + ey * ey <= half * half {
                        v.push(y * w + x);
                    }
                }
            }
            v
        };
        let (fw, fh) = (w as f64, h as f64);
        vec![
            ("speck r2 flat", disc(w / 5, h / 4, 2)),
            ("speck r6 flat", disc(w / 4, 3 * h / 4, 6)),
            ("speck r6 stripes", disc(3 * w / 4, h / 3, 6)),
            ("speck r4 on edge", disc(w / 2, h / 2, 4)),
            (
                "scratch across edge",
                line(fw * 0.3, fh * 0.6, fw * 0.7, fh * 0.6, 1.5),
            ),
            (
                "hair diagonal",
                line(fw * 0.35, fh * 0.15, fw * 0.9, fh * 0.9, 1.0),
            ),
            (
                "vertical scratch",
                line(fw * 0.15, fh * 0.1, fw * 0.15, fh * 0.9, 1.5),
            ),
            ("blob r14", disc(3 * w / 4, 3 * h / 4, 14)),
        ]
    }

    /// Error and grain of a fill against the hidden original, over the defect's pixels `at`.
    pub(crate) struct Quality {
        /// Root mean square error of the 5 x 5 means (the picture without its grain), 14-bit
        /// levels. A fill cannot know the grain it replaces: its own grain adds to a pixel's
        /// error however right it looks, so the error is of the picture under the grain.
        pub rmse: f64,
        /// High-pass (pixel minus its 3 x 3 mean) deviation over that of the original, on the
        /// pixels whose 3 x 3 neighborhood is all in the defect (None when under 30): how much
        /// grain the fill has, its seam left out.
        pub grain: Option<f64>,
        /// High-pass correlation of neighbors along x or along y (the larger), inside: streaks
        /// along one direction raise it.
        pub streak: f64,
    }

    pub(crate) fn quality(out: &Image, truth: &Image, at: &[usize]) -> Quality {
        let w = out.width;
        let set: std::collections::HashSet<usize> = at.iter().copied().collect();
        let inner =
            |i: usize| (0..9).all(|k| set.contains(&((i / w + k / 3 - 1) * w + i % w + k % 3 - 1)));
        let hp = |img: &Image, i: usize, c: usize| {
            let (x, y) = (i % w, i / w);
            let mut s = 0.0;
            for yy in y - 1..=y + 1 {
                for xx in x - 1..=x + 1 {
                    s += f64::from(img.data[(yy * w + xx) * 3 + c]);
                }
            }
            f64::from(img.data[i * 3 + c]) - s / 9.0
        };
        let mean5 = |img: &Image, i: usize, c: usize| {
            let (x, y) = (i % w, i / w);
            let mut s = 0.0;
            for yy in y - 2..=y + 2 {
                for xx in x - 2..=x + 2 {
                    s += f64::from(img.data[(yy * w + xx) * 3 + c]);
                }
            }
            s / 25.0
        };
        let (mut se, mut ho, mut ht, mut cx, mut cy, mut n, mut m) =
            (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0);
        for &i in at {
            let inside = inner(i);
            m += usize::from(inside);
            for c in 0..3 {
                let d = mean5(out, i, c) - mean5(truth, i, c);
                se += d * d;
                n += 1.0;
                if inside {
                    let (a, b) = (hp(out, i, c), hp(truth, i, c));
                    ho += a * a;
                    ht += b * b;
                    cx += a * hp(out, i + 1, c);
                    cy += a * hp(out, i + w, c);
                }
            }
        }
        Quality {
            rmse: (se / n).sqrt(),
            grain: (m >= 30).then(|| (ho / ht).sqrt()),
            streak: (cx.abs().max(cy.abs())) / ho.max(1.0),
        }
    }

    /// Each defect of [`defects`] darkened, marked exactly, filled both ways and compared with
    /// the picture under it. The texture fill keeps the grain (FlexColor's smooths it away or
    /// streaks it) and is closer to the original, or no worse than FlexColor's on smooth ground.
    #[test]
    fn texture_fill_restores_grain_and_structure() {
        let (w, h) = (240, 200);
        let truth = textured(w, h, 21);
        let mut cases = Vec::new();
        for (name, at) in defects(w, h) {
            let mut img = truth.clone();
            let mut mask = Mask::new(w, h);
            for &i in &at {
                img.data[i * 3..i * 3 + 3].iter_mut().for_each(|v| *v /= 5);
                mask.data[i] = state::BRUSH;
            }
            let run = |fill| {
                let p = Params {
                    level: 0.5,
                    dpi: 3200.0,
                    grain: false,
                    fill,
                };
                quality(&apply(&img, &p, Some(mask.clone())).0, &truth, &at)
            };
            let (fc, tx) = (run(Fill::FlexColor), run(Fill::Texture));
            if let Some(dir) = std::env::var_os("FLEXDRUM_FILL_OUT") {
                let p = |fill| Params {
                    level: 0.5,
                    dpi: 3200.0,
                    grain: false,
                    fill,
                };
                let outs = [
                    truth.clone(),
                    img.clone(),
                    apply(&img, &p(Fill::FlexColor), Some(mask.clone())).0,
                    apply(&img, &p(Fill::Texture), Some(mask.clone())).0,
                ];
                sheet(
                    &outs,
                    &at,
                    std::path::Path::new(&dir).join(format!("{name}.png")),
                );
            }
            let orig = quality(&truth, &truth, &at);
            let g = |q: &Quality| q.grain.map_or("  - ".into(), |g| format!("{g:.2}"));
            println!(
                "{name:20} {:4} px | FlexColor error {:5.1} grain {} streak {:.2} | Texture error {:5.1} grain {} streak {:.2} | original streak {:.2}",
                at.len(),
                fc.rmse,
                g(&fc),
                fc.streak,
                tx.rmse,
                g(&tx),
                tx.streak,
                orig.streak
            );
            cases.push((name, fc, tx));
        }
        for (name, fc, tx) in cases {
            if let Some(g) = tx.grain {
                assert!((0.8..1.25).contains(&g), "{name}: grain {g}");
            }
            // Where FlexColor's fill is close, the texture fill's error is the grain it copies.
            assert!(
                tx.rmse < (fc.rmse * 1.15).max(60.0),
                "{name}: error {} vs {}",
                tx.rmse,
                fc.rmse
            );
        }
    }

    /// 4x crops around `at`, side by side, gray of the 14-bit values stretched to the crop.
    fn sheet(imgs: &[Image], at: &[usize], path: std::path::PathBuf) {
        let w = imgs[0].width;
        let (x0, x1, y0, y1) = at.iter().fold((usize::MAX, 0, usize::MAX, 0), |b, &i| {
            (
                b.0.min(i % w),
                b.1.max(i % w),
                b.2.min(i / w),
                b.3.max(i / w),
            )
        });
        let (cx, cy) = ((x0 + x1) / 2, (y0 + y1) / 2);
        let side = 48usize;
        let (sx, sy) = (
            cx.saturating_sub(side / 2).min(w - side),
            cy.saturating_sub(side / 2).min(imgs[0].height - side),
        );
        let g = |img: &Image, x: usize, y: usize| {
            let i = ((sy + y) * w + sx + x) * 3;
            (0..3).map(|c| f64::from(img.data[i + c])).sum::<f64>() / 3.0
        };
        let mut v: Vec<f64> = (0..side * side)
            .map(|k| g(&imgs[0], k % side, k / side))
            .collect();
        v.sort_by(f64::total_cmp);
        let (lo, hi) = (v[side * side / 100], v[side * side - 1 - side * side / 100]);
        let z = 4;
        let mut out =
            image::GrayImage::new((imgs.len() * (side * z + 4)) as u32, (side * z) as u32);
        for (n, img) in imgs.iter().enumerate() {
            for y in 0..side * z {
                for x in 0..side * z {
                    let t = ((g(img, x / z, y / z) - lo) / (hi - lo) * 255.0).clamp(0.0, 255.0);
                    out.put_pixel(
                        (n * (side * z + 4) + x) as u32,
                        y as u32,
                        image::Luma([t as u8]),
                    );
                }
            }
        }
        out.save(path).unwrap();
    }

    /// The fill is the same run after run: pieces are independent, so the order cores take them in
    /// does not matter.
    #[test]
    fn texture_fill_is_deterministic() {
        let (w, h) = (240, 200);
        let mut img = textured(w, h, 5);
        let mut mask = Mask::new(w, h);
        for (_, at) in defects(w, h) {
            for i in at {
                img.data[i * 3..i * 3 + 3].iter_mut().for_each(|v| *v /= 5);
                mask.data[i] = state::SCRATCH;
            }
        }
        let p = Params {
            level: 0.5,
            dpi: 3200.0,
            grain: true,
            fill: Fill::Texture,
        };
        let a = apply(&img, &p, Some(mask.clone()));
        let b = std::thread::spawn(move || apply(&img, &p, Some(mask)))
            .join()
            .unwrap();
        assert!(a == b);
    }
}
