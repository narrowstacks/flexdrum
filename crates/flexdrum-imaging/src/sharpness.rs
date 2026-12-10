//! Local sharpness of a scan: a focus map of tiles, a check that one side or the center of the
//! frame is not softer than the rest (film bowed or not lying flat on the drum), and focus
//! peaking.
//!
//! Sharpness is measured in small blocks as the steepest 1-pixel step over the block's tonal
//! range: a crisp edge makes the whole change in one step (about 1), blur spreads it over several
//! pixels (down toward 0.2). The ratio cancels contrast, and does not depend much on what the
//! picture shows: fine foliage and a single building edge read alike when both are in focus.
//! Blocks with too little contrast to judge are left out, so flat sky reads "no texture", not
//! "soft". A tile's sharpness is the median of its blocks'.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::helpers::{luma_fast, percentile};
use crate::image::Image;
use crate::orient::Orient;

/// Side of the blocks sharpness is measured in, pixels.
const BLOCK: usize = 4;
/// Tile side for scans big enough, pixels of the image measured.
pub const TILE: usize = 64;
/// Smallest tile side, for small images (previews).
const MIN_TILE: usize = 16;
/// Smaller images get smaller tiles, so the short side has at least this many.
const MIN_TILES: usize = 12;
/// Tonal range of a block (over the frame's) below which it has too little contrast to judge.
const MIN_CONTRAST: f32 = 0.08;
/// ... and a block's range must exceed the noise's (the 10th percentile of all blocks') by this.
const NOISE_MARGIN: f32 = 2.5;
/// Share of a tile's blocks that must have contrast enough for the tile to be judged.
const MIN_TEXTURE: f32 = 0.08;
/// A third of the frame whose sharpness is below this share of the sharpest third's is softer.
const SOFT: f32 = 0.8;
/// ... and only when every band across the frame agrees by at least this much: a smooth change
/// across the whole frame, not a sharp subject against a soft background.
const SOFT_BAND: f32 = 0.9;
/// Share of the spread of sharpness that position across the frame must explain for a warning
/// (see [`FocusMap::explained`]).
const MIN_EXPLAINED: f32 = 0.45;
/// Peaking marks blocks, in tiles, at least this share of the frame's sharp level, and at
/// least `MIN_PEAK`.
const PEAK_SHARE: f32 = 0.75;
const MIN_PEAK: f32 = 0.3;

/// Square roots of 14-bit levels: steps closer to what the eye sees than linear values, so dense
/// and thin parts of the film weigh alike.
static SQRT: LazyLock<Vec<f32>> = LazyLock::new(|| (0..16384).map(|v| (v as f32).sqrt()).collect());

/// The frame's tonal range in square-root levels: 1st to 99th percentile of luma (from at most
/// about a million pixels), at least 1.
fn tonal_range(img: &Image) -> f32 {
    let n = img.width * img.height;
    if n == 0 {
        return 1.0;
    }
    let stride = (n / 1_000_000).max(1);
    let mut hist = vec![0u32; 16384];
    let mut count = 0u32;
    for px in img.data.as_chunks::<3>().0.iter().step_by(stride) {
        hist[usize::from(luma_fast(px))] += 1;
        count += 1;
    }
    let at = |q: f32| {
        let want = (count as f32 * q) as u32;
        let mut seen = 0;
        for (v, &c) in hist.iter().enumerate() {
            seen += c;
            if seen > want {
                return v;
            }
        }
        16383
    };
    (SQRT[at(0.99)] - SQRT[at(0.01)]).max(1.0)
}

/// The tile side used for a `width` x `height` image: [`TILE`], smaller for small images, a
/// multiple of the coarse block.
pub fn tile_for(width: usize, height: usize) -> usize {
    let t = (width.min(height) / MIN_TILES).clamp(MIN_TILE, TILE);
    t - t % BLOCK
}

/// One tile of a [`FocusMap`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tile {
    /// Median over the judged blocks of the steepest step over the block's range: about 1 for
    /// crisp edges, toward 0.2 when soft.
    pub sharpness: f32,
    /// Share of the tile's blocks with contrast enough to judge.
    pub texture: f32,
}

impl Tile {
    /// The sharpness, when the tile has texture enough to judge.
    pub fn judged(&self) -> Option<f32> {
        (self.texture >= MIN_TEXTURE).then_some(self.sharpness)
    }
}

/// Sharpness per tile of an image, in its own (film) orientation. Edge pixels that do not fill a
/// whole tile are left out.
#[derive(Clone, Debug, PartialEq)]
pub struct FocusMap {
    pub cols: usize,
    pub rows: usize,
    /// Tile side, pixels of the image measured.
    pub tile: usize,
    tiles: Vec<Tile>,
    /// The frame's sharp level: the 90th percentile of judged tiles.
    reference: f32,
}

impl FocusMap {
    /// Measures `img` in tiles of [`tile_for`] its size, on the worker pool.
    pub fn measure(img: &Image) -> FocusMap {
        FocusMap::measure_with(img, tile_for(img.width, img.height))
    }

    /// Measures `img` in tiles of `tile` pixels (rounded down to a multiple of 4, at least 8).
    pub fn measure_with(img: &Image, tile: usize) -> FocusMap {
        FocusMap::measure_all(img, tile, None).0
    }

    /// [`FocusMap::measure`] and focus peaking on a `width` x `height` grid (the size the image
    /// is shown at), in one pass.
    pub fn measure_peaks(img: &Image, width: usize, height: usize) -> (FocusMap, Peaks) {
        let tile = tile_for(img.width, img.height);
        let (map, peaks) = FocusMap::measure_all(img, tile, Some((width, height)));
        (map, peaks.unwrap_or_default())
    }

    fn measure_all(
        img: &Image,
        tile: usize,
        grid: Option<(usize, usize)>,
    ) -> (FocusMap, Option<Peaks>) {
        let t = (tile - tile % BLOCK).max(2 * BLOCK);
        let (cols, rows) = (img.width / t, img.height / t);
        let range = tonal_range(img);
        let n = (t / BLOCK).pow(2);
        // Blocks are worked out again in each pass rather than kept: a 400 MP scan has 25
        // million of them.
        let each_tile = |indices: Vec<usize>, f: &(dyn Fn(usize, &[Block]) + Sync)| {
            let per = indices.len().div_ceil(flexdrum_pool::threads()).max(1);
            flexdrum_pool::map(indices.chunks(per), |chunk| {
                let mut l = vec![0f32; t * t];
                let mut b = vec![Block::default(); n];
                for &i in chunk {
                    tile_blocks(img, (i % cols) * t, (i / cols) * t, t, &mut l, &mut b);
                    f(i, &b);
                }
            });
        };
        // Noise and grain: the range of the flattest blocks, from up to about 2000 tiles.
        let ranges = std::sync::Mutex::new(Vec::new());
        let every = ((cols * rows) / 2000).max(1);
        each_tile((0..cols * rows).step_by(every).collect(), &|_, b| {
            let r: Vec<f32> = b.iter().map(|b| b.range).collect();
            ranges.lock().unwrap_or_else(|e| e.into_inner()).extend(r);
        });
        let mut ranges = ranges.into_inner().unwrap_or_else(|e| e.into_inner());
        let noise = percentile(&mut ranges, 0.1).unwrap_or(0.0);
        let floor = (MIN_CONTRAST * range).max(NOISE_MARGIN * noise);
        let tiles: Vec<std::sync::OnceLock<Tile>> = (0..cols * rows)
            .map(|_| std::sync::OnceLock::new())
            .collect();
        each_tile((0..cols * rows).collect(), &|i, b| {
            let mut r: Vec<f32> = b
                .iter()
                .filter(|b| b.range >= floor)
                .map(|b| b.step / b.range)
                .collect();
            let _ = tiles[i].set(Tile {
                texture: r.len() as f32 / n as f32,
                sharpness: percentile(&mut r, 0.5).unwrap_or(0.0),
            });
        });
        let tiles: Vec<Tile> = tiles
            .into_iter()
            .map(|t| t.into_inner().unwrap_or_default())
            .collect();
        let mut judged: Vec<f32> = tiles.iter().filter_map(Tile::judged).collect();
        let reference = percentile(&mut judged, 0.9).unwrap_or(1.0).max(1e-6);
        let peaks = grid.map(|(w, h)| {
            let cells: Vec<AtomicBool> = (0..w * h).map(|_| AtomicBool::new(false)).collect();
            let side = t / BLOCK;
            let crisp = (PEAK_SHARE * reference).max(MIN_PEAK);
            // Only in tiles that are sharp as a whole: blur keeps some steep steps (the
            // flat-topped edges of a blurred thin line). The other tiles are not read again.
            let sharp = (0..cols * rows)
                .filter(|&i| tiles[i].judged().is_some_and(|s| s >= crisp))
                .collect();
            each_tile(sharp, &|i, blocks| {
                for (k, b) in blocks.iter().enumerate() {
                    if b.range < floor || b.step < crisp * b.range {
                        continue;
                    }
                    // The block's edge pixels.
                    let x0 = (i % cols) * t + (k % side) * BLOCK;
                    let y0 = (i / cols) * t + (k / side) * BLOCK;
                    for j in 0..BLOCK * BLOCK {
                        if b.edges & (1 << j) != 0 {
                            // Both sides of the step: the pixel and its right and lower
                            // neighbors.
                            let (x, y) = (x0 + j % BLOCK, y0 + j / BLOCK);
                            for (x, y) in [(x, y), (x + 1, y), (x, y + 1)] {
                                if x < img.width && y < img.height {
                                    cells[(y * h / img.height) * w + x * w / img.width]
                                        .store(true, Ordering::Relaxed);
                                }
                            }
                        }
                    }
                }
            });
            Peaks {
                width: w,
                height: h,
                cells: cells.into_iter().map(AtomicBool::into_inner).collect(),
            }
        });
        (
            FocusMap {
                cols,
                rows,
                tile: t,
                tiles,
                reference,
            },
            peaks,
        )
    }

    /// The map as bytes for a disk cache (little-endian, see [`FocusMap::from_bytes`]).
    pub fn to_bytes(&self, out: &mut Vec<u8>) {
        put_u32(out, self.cols);
        put_u32(out, self.rows);
        put_u32(out, self.tile);
        out.extend(self.reference.to_le_bytes());
        for t in &self.tiles {
            out.extend(t.sharpness.to_le_bytes());
            out.extend(t.texture.to_le_bytes());
        }
    }

    /// A map from [`FocusMap::to_bytes`], advancing `b`; None if it does not read back whole.
    pub fn from_bytes(b: &mut &[u8]) -> Option<FocusMap> {
        let (cols, rows, tile) = (take_u32(b)?, take_u32(b)?, take_u32(b)?);
        let reference = take_f32(b)?;
        let tiles = (0..cols.checked_mul(rows)?)
            .map(|_| {
                Some(Tile {
                    sharpness: take_f32(b)?,
                    texture: take_f32(b)?,
                })
            })
            .collect::<Option<Vec<Tile>>>()?;
        Some(FocusMap {
            cols,
            rows,
            tile,
            tiles,
            reference,
        })
    }

    pub fn tile(&self, col: usize, row: usize) -> Tile {
        self.tiles[row * self.cols + col]
    }

    /// Sharpness of a tile against the frame's sharp level (1 = as sharp as the sharpest part
    /// of the frame), None where there is too little texture to judge.
    pub fn relative(&self, col: usize, row: usize) -> Option<f32> {
        self.tile(col, row)
            .judged()
            .map(|s| (s / self.reference).min(1.0))
    }

    /// Tiles with texture enough to judge.
    pub fn judged(&self) -> usize {
        self.tiles.iter().filter(|t| t.judged().is_some()).count()
    }

    /// Median judged sharpness of the tiles in thirds `cols` x `rows` (ranges of thirds), when
    /// enough of them have texture.
    fn region(&self, cols: std::ops::Range<usize>, rows: std::ops::Range<usize>) -> Option<f32> {
        let (ic, ir) = self.inner();
        let part = |r: &std::ops::Range<usize>, k: usize| r.start + r.len() * k / 3;
        let (c0, c1) = (part(&ic, cols.start), part(&ic, cols.end));
        let (r0, r1) = (part(&ir, rows.start), part(&ir, rows.end));
        let mut v: Vec<f32> = (r0..r1)
            .flat_map(|r| (c0..c1).map(move |c| (c, r)))
            .filter_map(|(c, r)| self.tile(c, r).judged())
            .collect();
        let total = (c1 - c0) * (r1 - r0);
        if v.len() < 2 || v.len() * 5 < total {
            return None;
        }
        percentile(&mut v, 0.5)
    }

    /// The tiles the check looks at: all but the outer ring, which often holds the film's
    /// edge or the holder.
    fn inner(&self) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let ring = |n: usize| if n >= 5 { 1..n - 1 } else { 0..n };
        (ring(self.cols), ring(self.rows))
    }

    /// How much of the spread of (log) sharpness over the frame the position along `axis`
    /// explains, 0..1 (the correlation ratio over sixths of the frame). Film that is bowed or
    /// tilted changes sharpness smoothly with position; depth of field in the picture follows
    /// the subject, so much of its spread is within each sixth.
    pub fn explained(&self, axis: Axis) -> f32 {
        let (ic, ir) = self.inner();
        let mut bins = [(0f64, 0usize); 6];
        let mut all = Vec::new();
        for r in ir.clone() {
            for c in ic.clone() {
                let Some(v) = self.tile(c, r).judged().filter(|v| *v > 0.0) else {
                    continue;
                };
                let v = f64::from(v.ln());
                let b = match axis {
                    Axis::Across => (c - ic.start) * 6 / ic.len(),
                    Axis::Along => (r - ir.start) * 6 / ir.len(),
                };
                bins[b].0 += v;
                bins[b].1 += 1;
                all.push(v);
            }
        }
        if all.len() < 2 {
            return 0.0;
        }
        let mean = all.iter().sum::<f64>() / all.len() as f64;
        let total: f64 = all.iter().map(|v| (v - mean).powi(2)).sum();
        let between: f64 = bins
            .iter()
            .filter(|b| b.1 > 0)
            .map(|&(sum, n)| n as f64 * (sum / n as f64 - mean).powi(2))
            .sum();
        if total > 0.0 {
            (between / total) as f32
        } else {
            0.0
        }
    }

    /// Whether one third of the frame (left, center or right; top, middle or bottom) is clearly
    /// softer than another, consistently along the whole frame. A sharp subject against a soft
    /// background is a patch, not a gradient across the frame, and does not count.
    pub fn check(&self) -> Option<SoftRegion> {
        if self.cols < 3 || self.rows < 3 {
            return None;
        }
        let mut found: Option<SoftRegion> = None;
        for axis in [Axis::Across, Axis::Along] {
            if self.explained(axis) < MIN_EXPLAINED {
                continue;
            }
            // Band k of this axis, over thirds `other` of the other axis.
            let cell = |k: usize, other: std::ops::Range<usize>| match axis {
                Axis::Across => self.region(k..k + 1, other),
                Axis::Along => self.region(other, k..k + 1),
            };
            let bands: Vec<Option<f32>> = (0..3).map(|k| cell(k, 0..3)).collect();
            let Some((sharp, top)) = bands
                .iter()
                .enumerate()
                .filter_map(|(k, b)| b.map(|b| (k, b)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
            else {
                continue;
            };
            // Band k is softer than the sharpest in every band across the frame that can tell.
            let consistent = |k: usize| {
                let mut agree = 0;
                for m in 0..3 {
                    if let (Some(a), Some(b)) = (cell(k, m..m + 1), cell(sharp, m..m + 1)) {
                        if a >= SOFT_BAND * b {
                            return false;
                        }
                        agree += 1;
                    }
                }
                agree >= 2
            };
            let soft: Vec<(usize, f32)> = (0..3)
                .filter(|&k| k != sharp)
                .filter_map(|k| bands[k].map(|b| (k, b / top)))
                .filter(|&(k, r)| r < SOFT && consistent(k))
                .collect();
            let candidate = match soft.as_slice() {
                [] => None,
                [(0, a), (2, b)] => Some(SoftRegion {
                    axis,
                    soft: Third::Edges,
                    sharp: Third::Center,
                    ratio: a.max(*b),
                }),
                _ => soft
                    .iter()
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|&(k, r)| {
                        // A soft edge against the opposite edge when that is about as sharp:
                        // the frame changes from one side to the other.
                        let opposite = 2 - k;
                        let sharp = match bands[opposite] {
                            Some(b) if k != 1 && b >= SOFT_BAND * top => opposite,
                            _ => sharp,
                        };
                        SoftRegion {
                            axis,
                            soft: Third::from_index(k),
                            sharp: Third::from_index(sharp),
                            ratio: r,
                        }
                    }),
            };
            if let Some(c) = candidate
                && found.as_ref().is_none_or(|f| c.ratio < f.ratio)
            {
                found = Some(c);
            }
        }
        found
    }
}

/// What a block of [`BLOCK`] x [`BLOCK`] pixels holds.
#[derive(Clone, Copy, Default)]
struct Block {
    /// Steepest step from a pixel of the block to its right or lower neighbor.
    step: f32,
    /// Tonal range of the block and the row and column past it (where its steps land).
    range: f32,
    /// Pixels of the block (bit `y * BLOCK + x`) whose step is near the steepest: the edge.
    edges: u16,
}

/// The [`Block`]s of the tile at `x0, y0`, into `out`.
fn tile_blocks(img: &Image, x0: usize, y0: usize, t: usize, l: &mut [f32], out: &mut [Block]) {
    for y in 0..t {
        let row = &img.row(y0 + y)[x0 * 3..(x0 + t) * 3];
        for (dst, px) in l[y * t..(y + 1) * t].iter_mut().zip(row.as_chunks::<3>().0) {
            *dst = SQRT[usize::from(luma_fast(px))];
        }
    }
    let n = t / BLOCK;
    let mut steps = [0f32; BLOCK * BLOCK];
    for by in 0..n {
        for bx in 0..n {
            let (x0, y0) = (bx * BLOCK, by * BLOCK);
            let (x1, y1) = ((x0 + BLOCK + 1).min(t), (y0 + BLOCK + 1).min(t));
            let (mut lo, mut hi, mut step) = (f32::MAX, f32::MIN, 0f32);
            for y in y0..y1 {
                for x in x0..x1 {
                    let v = l[y * t + x];
                    lo = lo.min(v);
                    hi = hi.max(v);
                    if x < x0 + BLOCK && y < y0 + BLOCK {
                        let mut s = 0f32;
                        if x + 1 < t {
                            s = s.max((l[y * t + x + 1] - v).abs());
                        }
                        if y + 1 < t {
                            s = s.max((l[(y + 1) * t + x] - v).abs());
                        }
                        steps[(y - y0) * BLOCK + x - x0] = s;
                        step = step.max(s);
                    }
                }
            }
            let mut edges = 0u16;
            for (i, s) in steps.iter().enumerate() {
                if *s >= 0.75 * step {
                    edges |= 1 << i;
                }
            }
            out[by * n + bx] = Block {
                step,
                range: hi - lo,
                edges,
            };
        }
    }
}

/// The direction of a [`SoftRegion`]'s thirds, in film space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Left, center and right thirds of the scan: across the drum, along the CCD line.
    Across,
    /// Top, middle and bottom thirds: along the drum's turn.
    Along,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Third {
    /// Left or top, in film space.
    First,
    Center,
    /// Right or bottom.
    Last,
    /// Both outer thirds.
    Edges,
}

impl Third {
    fn from_index(k: usize) -> Third {
        match k {
            0 => Third::First,
            1 => Third::Center,
            _ => Third::Last,
        }
    }
}

/// A third of the frame clearly softer than another (see [`FocusMap::check`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoftRegion {
    pub axis: Axis,
    pub soft: Third,
    pub sharp: Third,
    /// Sharpness of the soft third over the sharp one's.
    pub ratio: f32,
}

impl SoftRegion {
    /// "left edge softer than center: film may be bowed", with sides named as the picture is
    /// shown when turned by `o` from film space.
    pub fn message(&self, o: Orient) -> String {
        format!(
            "{} softer than {}: film may be bowed",
            self.name(self.soft, o),
            self.name(self.sharp, o)
        )
    }

    fn name(&self, t: Third, o: Orient) -> String {
        let at = |f: f32| match self.axis {
            Axis::Across => o.point((f, 0.5)),
            Axis::Along => o.point((0.5, f)),
        };
        let side = |(x, y): (f32, f32)| {
            if (x - 0.5).abs() > (y - 0.5).abs() {
                if x < 0.5 { "left" } else { "right" }
            } else if y < 0.5 {
                "top"
            } else {
                "bottom"
            }
        };
        match t {
            Third::Center => "center".into(),
            Third::First => format!("{} edge", side(at(1.0 / 6.0))),
            Third::Last => format!("{} edge", side(at(5.0 / 6.0))),
            Third::Edges => {
                let (a, b) = (side(at(1.0 / 6.0)), side(at(5.0 / 6.0)));
                let (a, b) = if matches!(a, "left" | "top") {
                    (a, b)
                } else {
                    (b, a)
                };
                format!("{a} and {b} edges")
            }
        }
    }
}

/// Focus peaking on a grid (usually the size the image is shown at): a cell is set where a block
/// of the scan under it is nearly as crisp as the sharpest part of the frame. Measured at the
/// scan's own resolution, so it shows the scan's sharpness, not the view's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Peaks {
    pub width: usize,
    pub height: usize,
    pub cells: Vec<bool>,
}

impl Peaks {
    pub fn get(&self, x: usize, y: usize) -> bool {
        self.cells[y * self.width + x]
    }

    /// The peaks as bytes for a disk cache: width and height, then the cells as bits.
    pub fn to_bytes(&self, out: &mut Vec<u8>) {
        put_u32(out, self.width);
        put_u32(out, self.height);
        out.extend(
            self.cells
                .chunks(8)
                .map(|c| c.iter().rev().fold(0u8, |b, &on| b << 1 | u8::from(on))),
        );
    }

    /// Peaks from [`Peaks::to_bytes`], advancing `b`; None if they do not read back whole.
    pub fn from_bytes(b: &mut &[u8]) -> Option<Peaks> {
        let (width, height) = (take_u32(b)?, take_u32(b)?);
        let n = width.checked_mul(height)?;
        let bits = take(b, n.div_ceil(8))?;
        Some(Peaks {
            width,
            height,
            cells: (0..n).map(|i| bits[i / 8] >> (i % 8) & 1 == 1).collect(),
        })
    }
}

fn put_u32(out: &mut Vec<u8>, v: usize) {
    out.extend((v as u32).to_le_bytes());
}

fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, rest) = b.split_at_checked(n)?;
    *b = rest;
    Some(head)
}

fn take_u32(b: &mut &[u8]) -> Option<usize> {
    Some(u32::from_le_bytes(take(b, 4)?.try_into().ok()?) as usize)
}

fn take_f32(b: &mut &[u8]) -> Option<f32> {
    Some(f32::from_le_bytes(take(b, 4)?.try_into().ok()?))
}

/// The row of `img` between rows `y0..y1` with the most fine detail across columns `x0..x1`:
/// the mean squared step between neighbors, in square-root levels. A line scan focused on it
/// has edges to judge, where one through sky or film base has none. None for an empty range or
/// rows with no detail at all.
pub fn most_detailed_row(
    img: &Image,
    (x0, x1): (usize, usize),
    (y0, y1): (usize, usize),
) -> Option<usize> {
    let (x1, y1) = (x1.min(img.width), y1.min(img.height));
    if x1 < x0 + 2 {
        return None;
    }
    (y0..y1)
        .map(|y| {
            let row = &img.data[(y * img.width + x0) * 3..(y * img.width + x1) * 3];
            let luma: Vec<f32> = row
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| SQRT[usize::from(luma_fast(p))])
                .collect();
            let detail = luma.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>()
                / (luma.len() - 1) as f32;
            (y, detail)
        })
        .filter(|&(_, d)| d > 0.0)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(y, _)| y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_detailed_row_is_found_inside_the_range() {
        // Flat but for rows 10 (texture) and 30 (more texture, outside the range asked).
        let mut img = Image::new(40, 40);
        img.data.fill(6000);
        for x in 0..40 {
            let v = if x % 2 == 0 { 3000 } else { 9000 };
            img.data[(10 * 40 + x) * 3..(10 * 40 + x) * 3 + 3].fill(v);
            img.data[(30 * 40 + x) * 3..(30 * 40 + x) * 3 + 3].fill(if v == 3000 {
                0
            } else {
                16000
            });
        }
        assert_eq!(most_detailed_row(&img, (0, 40), (0, 20)), Some(10));
        assert_eq!(most_detailed_row(&img, (0, 40), (0, 40)), Some(30));
        assert_eq!(most_detailed_row(&img, (0, 40), (12, 20)), None);
        assert_eq!(most_detailed_row(&img, (5, 6), (0, 40)), None);
    }

    /// Random 6-pixel blocks of strong contrast: texture with crisp edges everywhere.
    fn blocks(w: usize, h: usize) -> Image {
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let mut k = ((x / 6) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                    ^ ((y / 6) as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
                k ^= k >> 31;
                k = k.wrapping_mul(0xBF58_476D_1CE4_E5B9);
                k ^= k >> 29;
                let v = 1500 + (k % 12000) as u16;
                img.data[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[v, v, v]);
            }
        }
        img
    }

    /// `img` with each pixel averaged over a square of radius `r(x, y)`.
    fn blur(img: &Image, r: impl Fn(usize, usize) -> usize) -> Image {
        let (w, h) = (img.width, img.height);
        let mut sum = vec![0f64; (w + 1) * (h + 1)];
        for y in 0..h {
            for x in 0..w {
                sum[(y + 1) * (w + 1) + x + 1] = f64::from(img.data[(y * w + x) * 3])
                    + sum[y * (w + 1) + x + 1]
                    + sum[(y + 1) * (w + 1) + x]
                    - sum[y * (w + 1) + x];
            }
        }
        let mut out = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let r = r(x, y);
                let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
                let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
                let s = sum[y1 * (w + 1) + x1] - sum[y0 * (w + 1) + x1] - sum[y1 * (w + 1) + x0]
                    + sum[y0 * (w + 1) + x0];
                let v = (s / ((x1 - x0) * (y1 - y0)) as f64) as u16;
                out.data[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[v, v, v]);
            }
        }
        out
    }

    fn column_means(m: &FocusMap) -> Vec<f32> {
        (0..m.cols)
            .map(|c| {
                (0..m.rows)
                    .filter_map(|r| m.tile(c, r).judged())
                    .sum::<f32>()
                    / m.rows as f32
            })
            .collect()
    }

    #[test]
    fn map_and_peaks_read_back_from_bytes() {
        let (w, h) = (384, 256);
        let img = blur(&blocks(w, h), |x, _| if x < w / 2 { 0 } else { 3 });
        let (map, peaks) = FocusMap::measure_peaks(&img, 101, 67);
        assert!(peaks.cells.iter().any(|&c| c) && peaks.cells.iter().any(|&c| !c));
        let mut b = Vec::new();
        map.to_bytes(&mut b);
        peaks.to_bytes(&mut b);
        let mut r = b.as_slice();
        assert_eq!(FocusMap::from_bytes(&mut r).as_ref(), Some(&map));
        assert_eq!(Peaks::from_bytes(&mut r).as_ref(), Some(&peaks));
        assert!(r.is_empty());
        // Cut short, nothing reads back.
        let mut short = &b[..b.len() - 1];
        assert!(FocusMap::from_bytes(&mut short).is_some());
        assert!(Peaks::from_bytes(&mut short).is_none());
    }

    #[test]
    fn sharp_and_blurred_halves_map_and_warn() {
        let (w, h) = (768, 512);
        let img = blur(&blocks(w, h), |x, _| if x < w / 2 { 0 } else { 3 });
        let m = FocusMap::measure_with(&img, 64);
        assert_eq!((m.cols, m.rows), (12, 8));
        assert_eq!(m.judged(), 96, "every tile has texture");
        for r in 0..m.rows {
            for c in 0..m.cols {
                let rel = m.relative(c, r).unwrap();
                if c < 6 {
                    assert!(rel > 0.8, "sharp tile {c},{r}: {rel}");
                } else if c > 6 {
                    assert!(rel < 0.6, "blurred tile {c},{r}: {rel}");
                }
            }
        }
        let soft = m.check().expect("the blurred half warns");
        assert_eq!((soft.axis, soft.soft), (Axis::Across, Third::Last));
        assert_eq!(
            soft.message(Orient::IDENTITY),
            "right edge softer than left edge: film may be bowed"
        );
    }

    #[test]
    fn blur_growing_across_ranks_the_tiles_and_warns() {
        let (w, h) = (1024, 512);
        let img = blur(&blocks(w, h), |x, _| x * 4 / w);
        let m = FocusMap::measure(&img);
        // The blur steps up every quarter of the width: each quarter is softer than the last.
        let means = column_means(&m);
        let q = m.cols / 4;
        let quarters: Vec<f32> = (0..4)
            .map(|k| means[k * q..(k + 1) * q].iter().sum::<f32>() / q as f32)
            .collect();
        for pair in quarters.windows(2) {
            assert!(
                pair[1] < pair[0] * 0.9,
                "quarters out of order: {quarters:?}"
            );
        }
        let soft = m.check().expect("the gradient warns");
        assert_eq!(soft.soft, Third::Last);
    }

    #[test]
    fn uniformly_sharp_or_soft_frames_do_not_warn() {
        let sharp = blocks(768, 512);
        assert_eq!(FocusMap::measure(&sharp).check(), None);
        let soft = blur(&sharp, |_, _| 2);
        assert_eq!(FocusMap::measure(&soft).check(), None);
    }

    #[test]
    fn a_sharp_subject_on_a_soft_background_does_not_warn() {
        // Shallow depth of field: a sharp disc in the middle, everything around it blurred.
        let (w, h) = (900, 600);
        let img = blur(&blocks(w, h), |x, y| {
            let (dx, dy) = (x as f32 - 450.0, y as f32 - 300.0);
            if dx.hypot(dy) < 150.0 { 0 } else { 3 }
        });
        let m = FocusMap::measure(&img);
        let center = m.relative(m.cols / 2, m.rows / 2).unwrap();
        let corner = m.relative(0, 0).unwrap();
        assert!(center > 0.9 && corner < 0.6, "{center} {corner}");
        assert_eq!(m.check(), None);
    }

    #[test]
    fn a_soft_center_names_the_center() {
        let (w, h) = (900, 600);
        let img = blur(
            &blocks(w, h),
            |x, _| if (300..600).contains(&x) { 3 } else { 0 },
        );
        let soft = FocusMap::measure(&img).check().unwrap();
        assert_eq!(soft.soft, Third::Center);
        assert!(
            soft.message(Orient::IDENTITY)
                .starts_with("center softer than")
        );
        let edges = blur(
            &blocks(w, h),
            |x, _| if (300..600).contains(&x) { 0 } else { 3 },
        );
        let soft = FocusMap::measure(&edges).check().unwrap();
        assert_eq!((soft.soft, soft.sharp), (Third::Edges, Third::Center));
        assert_eq!(
            soft.message(Orient::IDENTITY),
            "left and right edges softer than center: film may be bowed"
        );
    }

    #[test]
    fn flat_areas_are_not_judged() {
        let (w, h) = (512, 512);
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let v = 4000 + (x * 4) as u16;
                img.data[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[v, v, v]);
            }
        }
        let m = FocusMap::measure(&img);
        assert_eq!(m.judged(), 0);
        assert_eq!(m.check(), None);
    }

    #[test]
    fn sides_are_named_as_shown() {
        let s = SoftRegion {
            axis: Axis::Across,
            soft: Third::Last,
            sharp: Third::First,
            ratio: 0.5,
        };
        let right = Orient::IDENTITY.rotated(1);
        assert_eq!(
            s.message(right),
            "bottom edge softer than top edge: film may be bowed"
        );
        assert_eq!(
            s.message(Orient::IDENTITY.flipped()),
            "left edge softer than right edge: film may be bowed"
        );
    }

    #[test]
    fn peaking_marks_the_sharp_half_only() {
        let (w, h) = (600, 400);
        let img = blur(&blocks(w, h), |x, _| if x < w / 2 { 0 } else { 3 });
        let (pw, ph) = (300, 200);
        let (_, p) = FocusMap::measure_peaks(&img, pw, ph);
        let share = |x0: usize, x1: usize| {
            let n = (0..ph)
                .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                .filter(|&(x, y)| p.get(x, y))
                .count();
            n as f32 / ((x1 - x0) * ph) as f32
        };
        let (sharp, soft) = (share(0, 140), share(160, 300));
        assert!(sharp > 0.1, "sharp half peaks: {sharp}");
        assert!(soft < 0.01, "blurred half does not: {soft}");
    }
}
