//! Fills kept from one repair of a scan to the next, so a dust edit refills only the defects it
//! touched (`docs/roadmap/dust-spotting.md`, phase 3).
//!
//! Both fills read only pixels near a defect, so each part of the marks can be filled on its own
//! and kept under what it read:
//!
//! - FlexColor's fill reads no farther than [`REACH`] from its marks. Marks are grouped into
//!   clusters, every two marks closer than that in the same cluster; a cluster fills alike
//!   alone or with the rest of the scan, so it is kept under its own marks. Clusters also fill
//!   on every core.
//! - The texture fill heals a piece from the clean film its search reached. A piece is kept
//!   with the box its search read and the marks in that box, and reused while both are the same.
//!
//! What no piece healed is peeled afresh each time: it is cheap and reads its neighbors' fills.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use super::texture::Sets;
use super::{Fill, Marks, Sparse, repair};
use crate::image::Image;

/// How far (pixels, along either axis) FlexColor's fill reads from the marks it fills: the clean
/// pixel past the end of a run, and the grain of the 8 rows above that pixel and the row above
/// those (see [`repair`]).
pub(super) const REACH: usize = 12;

/// A box of scan pixels: x0, y0, x1, y1, the ends excluded.
pub type PixelBox = (usize, usize, usize, usize);

/// Fills kept for later repairs of one scan. Shared between threads; a repair with different
/// marks keeps what still applies and lets the rest go.
#[derive(Default)]
pub struct FillCache {
    kept: Mutex<Kept>,
}

#[derive(Default)]
struct Kept {
    /// What the fills were made for: the scan's size, the fill and its run limit.
    made_for: Option<(usize, usize, Fill, usize)>,
    clusters: HashMap<u64, Cluster>,
    pieces: HashMap<u64, Healed>,
    /// Parts filled afresh (not kept) by the last repair.
    refilled: usize,
}

/// A FlexColor cluster: its marks and their fills (None where the fill left a pixel alone).
struct Cluster {
    at: Vec<usize>,
    states: Vec<u8>,
    px: Vec<Option<[u16; 3]>>,
}

/// A texture piece's heal: its pixels, the box its search read, the marks there, and its fill
/// (None when no source fit).
#[derive(Clone)]
pub(super) struct Healed {
    pub at: Vec<usize>,
    pub reads: PixelBox,
    pub seen: u64,
    pub px: Option<Vec<[u16; 3]>>,
}

impl FillCache {
    /// Parts of the marks the last repair filled afresh rather than from the cache.
    pub fn refilled(&self) -> usize {
        self.lock().refilled
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts a repair of a `size` scan with `fill` and run limit `limit`: fills made for
    /// anything else go.
    fn begin(&self, size: (usize, usize), fill: Fill, limit: usize) {
        let mut k = self.lock();
        let on = Some((size.0, size.1, fill, limit));
        if k.made_for != on {
            *k = Kept {
                made_for: on,
                ..Kept::default()
            };
        }
    }

    /// The kept heal of the piece of pixels `at`, if what its search read is unchanged in
    /// `marks`.
    pub(super) fn healed(&self, at: &[usize], marks: &Marks) -> Option<Option<Vec<[u16; 3]>>> {
        let key = hash(at, &[]);
        let h = self
            .lock()
            .pieces
            .get(&key)
            .filter(|h| h.at == at)
            .cloned()?;
        (seen(marks, h.reads) == h.seen).then_some(h.px)
    }

    /// Keeps the heals `made` and those reused (`used`, by key) and lets the others go.
    pub(super) fn keep_pieces(&self, used: HashSet<u64>, made: Vec<Healed>) {
        let mut k = self.lock();
        k.refilled = made.len();
        k.pieces.retain(|key, _| used.contains(key));
        for h in made {
            k.pieces.insert(hash(&h.at, &[]), h);
        }
    }
}

/// A key for pixels `at` (and their states): a cheap fold, as keys are checked against the
/// pixels themselves before use.
pub(super) fn hash(at: &[usize], states: &[u8]) -> u64 {
    let h = at.iter().fold(at.len() as u64, |h, &i| mix(h, i as u64));
    states.iter().fold(h, |h, &s| mix(h, u64::from(s)))
}

/// A key for the marked pixels of `marks` in `r`.
pub(super) fn seen(marks: &Marks, r: PixelBox) -> u64 {
    let (x0, y0, x1, y1) = r;
    let w = marks.width;
    let mut h = 0;
    for y in y0..y1 {
        let a = marks.at.partition_point(|&i| i < y * w + x0);
        let b = marks.at.partition_point(|&i| i < y * w + x1);
        h = mix(h, (b - a) as u64);
        h = marks.at[a..b].iter().fold(h, |h, &i| mix(h, i as u64));
    }
    h
}

/// SplitMix64's finalizer over `h` and `v`.
fn mix(h: u64, v: u64) -> u64 {
    let mut z = (h ^ v).wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// FlexColor's fill of `marks` on `linear` (run limit `limit`), a cluster at a time on every
/// core, clusters kept in `cache` reused: the pixels written, in raster order, and their values
/// in the working scale. The same as [`repair`] over all the marks at once.
pub(super) fn flexcolor(
    linear: &Image,
    marks: &Marks,
    limit: usize,
    cache: Option<&FillCache>,
) -> (Vec<usize>, Vec<[u16; 3]>) {
    if let Some(c) = cache {
        c.begin((marks.width, marks.height), Fill::FlexColor, limit);
    }
    if marks.at.is_empty() {
        if let Some(c) = cache {
            c.keep_clusters(HashSet::new(), Vec::new());
        }
        return (Vec::new(), Vec::new());
    }
    let rows: Vec<usize> = (0..=linear.height)
        .map(|y| marks.at.partition_point(|&i| i < y * linear.width))
        .collect();
    let groups = clusters(marks);
    // Each slot's group, and its place in the group.
    let mut owner = vec![0u32; marks.at.len()];
    let mut local = vec![0u32; marks.at.len()];
    for (g, slots) in groups.iter().enumerate() {
        for (l, &k) in slots.iter().enumerate() {
            owner[k] = g as u32;
            local[k] = l as u32;
        }
    }
    let filled = flexdrum_pool::map(groups.iter().enumerate(), |(g, slots)| {
        let at: Vec<usize> = slots.iter().map(|&k| marks.at[k]).collect();
        let states: Vec<u8> = slots.iter().map(|&k| marks.states[k]).collect();
        let key = hash(&at, &states);
        if let Some(px) = cache.and_then(|c| c.cluster(key, &at, &states)) {
            return (key, px, None);
        }
        let mut work = Sparse {
            linear,
            marks,
            rows: &rows,
            group: (g as u32, &owner, &local),
            px: vec![None; slots.len()],
        };
        repair(&mut work, marks, slots, limit);
        let px: Vec<Option<[u16; 3]>> = work.px;
        let made = Cluster {
            at,
            states,
            px: px.clone(),
        };
        (key, px, Some(made))
    });
    // Each slot's fill, put back in raster order.
    let mut by_slot: Vec<Option<[u16; 3]>> = vec![None; marks.at.len()];
    let mut used = HashSet::new();
    let mut made = Vec::new();
    for ((key, px, m), slots) in filled.into_iter().zip(&groups) {
        for (&k, v) in slots.iter().zip(px) {
            by_slot[k] = v;
        }
        match m {
            Some(m) => made.push((key, m)),
            None => {
                used.insert(key);
            }
        }
    }
    if let Some(c) = cache {
        c.keep_clusters(used, made);
    }
    marks
        .at
        .iter()
        .zip(by_slot)
        .filter_map(|(&i, px)| Some((i, px?)))
        .unzip()
}

impl FillCache {
    fn cluster(&self, key: u64, at: &[usize], states: &[u8]) -> Option<Vec<Option<[u16; 3]>>> {
        let k = self.lock();
        let c = k.clusters.get(&key)?;
        (c.at == at && c.states == states).then(|| c.px.clone())
    }

    fn keep_clusters(&self, used: HashSet<u64>, made: Vec<(u64, Cluster)>) {
        let mut k = self.lock();
        k.refilled = made.len();
        k.clusters.retain(|key, _| used.contains(key));
        k.clusters.extend(made);
    }

    /// Starts a texture fill of a `size` scan.
    pub(super) fn begin_texture(&self, size: (usize, usize)) {
        self.begin(size, Fill::Texture, 0);
    }
}

/// The marks in groups FlexColor's fill can repair apart: slots of `marks.at`, each group in
/// raster order. The scan is cut into cells [`REACH`] pixels square; marks in the same cell or
/// in touching cells share a group, so two marks closer than [`REACH`] always do.
fn clusters(marks: &Marks) -> Vec<Vec<usize>> {
    let (w, h) = (marks.width, marks.height);
    let (cw, ch) = (w.div_ceil(REACH), h.div_ceil(REACH));
    let cell = |i: usize| (i / w / REACH) * cw + (i % w) / REACH;
    let mut used = vec![false; cw * ch];
    for &i in &marks.at {
        used[cell(i)] = true;
    }
    let mut sets = Sets::new(cw * ch);
    for cy in 0..ch {
        for cx in 0..cw {
            let c = cy * cw + cx;
            if !used[c] {
                continue;
            }
            if cx + 1 < cw && used[c + 1] {
                sets.union(c, c + 1);
            }
            if cy + 1 < ch {
                for nx in cx.saturating_sub(1)..(cx + 2).min(cw) {
                    if used[c + cw - cx + nx] {
                        sets.union(c, c + cw - cx + nx);
                    }
                }
            }
        }
    }
    let mut group = vec![u32::MAX; cw * ch];
    let mut out: Vec<Vec<usize>> = Vec::new();
    for (k, &i) in marks.at.iter().enumerate() {
        let root = sets.find(cell(i));
        if group[root] == u32::MAX {
            group[root] = out.len() as u32;
            out.push(Vec::new());
        }
        out[group[root] as usize].push(k);
    }
    out
}

/// Boxes of scan pixels whose value differs between two patches of a `width` scan (one written
/// by one and not the other, or written differently): the changed pixels of each 64 pixel cell,
/// boxed.
pub(super) fn changed(
    width: usize,
    a: (&[usize], &[[u16; 3]]),
    b: (&[usize], &[[u16; 3]]),
) -> Vec<PixelBox> {
    let mut diff = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.0.len() || j < b.0.len() {
        match (a.0.get(i), b.0.get(j)) {
            (Some(&p), Some(&q)) if p == q => {
                if a.1[i] != b.1[j] {
                    diff.push(p);
                }
                i += 1;
                j += 1;
            }
            (Some(&p), Some(&q)) if p < q => {
                diff.push(p);
                i += 1;
            }
            (Some(&p), None) => {
                diff.push(p);
                i += 1;
            }
            (_, Some(&q)) => {
                diff.push(q);
                j += 1;
            }
            (None, None) => unreachable!(),
        }
    }
    boxes(width, diff)
}

/// Pixels `at` (raster order, of a `width` scan) boxed: those of each 64 pixel cell.
pub(crate) fn boxes(width: usize, at: Vec<usize>) -> Vec<PixelBox> {
    const CELL: usize = 64;
    let mut cells: HashMap<(usize, usize), PixelBox> = HashMap::new();
    for p in at {
        let (x, y) = (p % width, p / width);
        let r = cells
            .entry((x / CELL, y / CELL))
            .or_insert((x, y, x + 1, y + 1));
        *r = (r.0.min(x), r.1.min(y), r.2.max(x + 1), r.3.max(y + 1));
    }
    let mut out: Vec<PixelBox> = cells.into_values().collect();
    out.sort_unstable_by_key(|r| (r.1, r.0));
    out
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Rng, grainy};
    use super::super::texture::tests::textured;
    use super::super::{Mask, Params, Patch, apply, state};
    use super::*;

    /// A defect: center, radius (0 is a pixel), and state. A scratch is a short vertical line.
    type Blob = (usize, usize, usize, u8);

    fn mask_of(w: usize, h: usize, blobs: &[Blob]) -> Mask {
        let mut m = Mask::new(w, h);
        for &(cx, cy, r, s) in blobs {
            if s == state::SCRATCH {
                for y in cy.saturating_sub(4 * r + 2)..(cy + 4 * r + 3).min(h) {
                    m.data[y * w + cx] = s;
                }
                continue;
            }
            let r2 = (r * r + r) as isize;
            for y in cy.saturating_sub(r)..(cy + r + 1).min(h) {
                for x in cx.saturating_sub(r)..(cx + r + 1).min(w) {
                    let (dx, dy) = (x as isize - cx as isize, y as isize - cy as isize);
                    if dx * dx + dy * dy <= r2 {
                        m.data[y * w + x] = s;
                    }
                }
            }
        }
        m
    }

    fn blob(rng: &mut Rng, w: usize, h: usize) -> Blob {
        let pick = |rng: &mut Rng, n: usize| (rng.next() * n as f64) as usize;
        let states = [state::DUST, state::GROWN, state::SCRATCH, state::BRUSH];
        (
            4 + pick(rng, w - 8),
            4 + pick(rng, h - 8),
            pick(rng, 4),
            states[pick(rng, 4)],
        )
    }

    fn params(fill: Fill, grain: bool) -> Params {
        Params {
            level: 0.6,
            dpi: 2400.0,
            grain,
            fill,
        }
    }

    /// Crowded defects, some a few pixels apart and some just past [`REACH`]: filled a cluster
    /// at a time, FlexColor's fill is the one-core pass over the whole scan.
    #[test]
    fn clusters_fill_as_the_whole_scan() {
        let (w, h) = (120, 140);
        for seed in 1..13 {
            let mut rng = Rng::new(seed);
            let img = grainy(w, h, seed);
            let mut blobs: Vec<Blob> = (0..30).map(|_| blob(&mut rng, w, h)).collect();
            // Rows of specks REACH - 1, REACH and REACH + 1 apart, down a column and along a row.
            for (n, gap) in [REACH - 1, REACH, REACH + 1].into_iter().enumerate() {
                blobs.push((20 + 30 * n, 10, 0, state::DUST));
                blobs.push((20 + 30 * n, 10 + gap, 1, state::GROWN));
                blobs.push((20 + 30 * n + gap, 10, 0, state::SCRATCH));
            }
            let mask = mask_of(w, h, &blobs);
            for grain in [false, true] {
                let p = params(Fill::FlexColor, grain);
                let (whole, _) = apply(&img, &p, Some(mask.clone()));
                let (patch, _) = Patch::find(&img, &p, Some(Marks::of(&mask)));
                assert_eq!(patch.apply(&img, 0, &p), whole, "seed {seed} grain {grain}");
            }
        }
    }

    /// After any sequence of edits (a defect added, one taken away, one changing state), a
    /// repair reusing the kept fills is the repair made afresh, and refills less than all of it.
    #[test]
    fn kept_fills_equal_fresh_ones_after_any_edits() {
        let (w, h) = (260, 260);
        for fill in [Fill::FlexColor, Fill::Texture] {
            let p = params(fill, false);
            let img = match fill {
                Fill::FlexColor => grainy(w, h, 4),
                Fill::Texture => textured(w, h, 4),
            };
            let cache = FillCache::default();
            let mut rng = Rng::new(7);
            let mut blobs: Vec<Blob> = (0..40).map(|_| blob(&mut rng, w, h)).collect();
            let mut before: Option<Patch> = None;
            let mut first = 0;
            for step in 0..16 {
                if step > 0 {
                    let n = (rng.next() * blobs.len() as f64) as usize;
                    match step % 3 {
                        0 => blobs.push(blob(&mut rng, w, h)),
                        1 => {
                            blobs.remove(n);
                        }
                        _ => {
                            blobs[n].3 = if blobs[n].3 == state::DUST {
                                state::GROWN
                            } else {
                                state::DUST
                            }
                        }
                    }
                }
                let marks = Marks::of(&mask_of(w, h, &blobs));
                let (kept, _) = Patch::find_kept(&img, &p, Some(marks.clone()), Some(&cache));
                let (fresh, _) = Patch::find(&img, &p, Some(marks));
                assert_eq!(kept, fresh, "{fill:?} step {step}");
                let parts = cache.refilled();
                if step == 0 {
                    assert!(parts > 15, "{fill:?}: {parts} parts");
                    first = parts;
                } else {
                    assert!(parts * 3 < first, "{fill:?} step {step}: refilled {parts}");
                    let all = (0, 0, w, h);
                    let boxes = kept.changed(before.as_ref().unwrap());
                    assert!(!boxes.contains(&all));
                }
                before = Some(kept);
            }
        }
    }

    /// A new speck changes the patch only in a box around it.
    #[test]
    fn changed_boxes_hold_what_an_edit_changed() {
        let (w, h) = (200, 120);
        let img = grainy(w, h, 2);
        let p = params(Fill::FlexColor, false);
        let blobs = [(30, 30, 1, state::DUST), (150, 90, 2, state::DUST)];
        let cache = FillCache::default();
        let (a, _) = Patch::find_kept(
            &img,
            &p,
            Some(Marks::of(&mask_of(w, h, &blobs))),
            Some(&cache),
        );
        let more = [blobs[0], blobs[1], (100, 60, 1, state::DUST)];
        let (b, _) = Patch::find_kept(
            &img,
            &p,
            Some(Marks::of(&mask_of(w, h, &more))),
            Some(&cache),
        );
        assert_eq!(cache.refilled(), 1);
        assert_eq!(b.changed(&a), vec![(99, 59, 102, 62)]);
        assert_eq!(a.changed(&b), vec![(99, 59, 102, 62)]);
        assert_eq!(a.changed(&a), vec![]);
    }
}
