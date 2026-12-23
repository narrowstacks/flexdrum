//! Tiles of the full-resolution render, for zoom past the working copy's resolution: the
//! viewer shows the scaled working copy, and over it the tiles it can see, rendered from the
//! whole scan on a worker and kept per document until the render key changes. Each tile carries
//! its own clipping and dust mask overlays, the matching parts of the full-size overlays.

use std::collections::HashMap;
use std::sync::Arc;

use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::tile::{self, Rect, SharedRepair};
use gpui_kit::RenderImage;

use crate::render::{self, LazyClipMap, RenderInput, RepairCache};

/// Side of a tile, full-resolution pixels.
pub const TILE: usize = 512;
/// Most tiles one worker job renders, so a pan soon gets the tiles it now needs.
const BATCH: usize = 8;

/// A tile's column and row.
pub type TileId = (u32, u32);

/// The overlays a tile can carry over its picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Overlays {
    pub shadows: bool,
    pub highlights: bool,
    pub dust: bool,
}

impl Overlays {
    fn covers(self, want: Overlays) -> bool {
        (self.shadows || !want.shadows)
            && (self.highlights || !want.highlights)
            && (self.dust || !want.dust)
    }

    fn or(self, o: Overlays) -> Overlays {
        Overlays {
            shadows: self.shadows || o.shadows,
            highlights: self.highlights || o.highlights,
            dust: self.dust || o.dust,
        }
    }
}

/// A rendered tile: its picture, and the overlays made for it so far. An overlay that would
/// show nothing is None.
#[derive(Clone)]
pub struct Tile {
    pub image: Arc<RenderImage>,
    /// Which of its pixels are clipped, in the output space: made with the first clipping
    /// overlay from the developed pixels kept with the tile while it is in view, so switching
    /// an overlay on does not develop the tile again. None for tiles drawn without overlays.
    clip: Option<Arc<LazyClipMap>>,
    pub shadows: Option<Arc<RenderImage>>,
    pub highlights: Option<Arc<RenderImage>>,
    pub dust: Option<Arc<RenderImage>>,
    /// The overlays made (shown or None).
    made: Overlays,
}

/// One document's tiles of one setting.
#[derive(Default)]
pub struct Tiles {
    /// The render key the tiles are of (see `Doc::rendered_key`).
    key: u64,
    /// The render key without the dust edits: tiles outlive a change of the edits alone, but
    /// for those the edit reaches.
    base: u64,
    /// The whole-scan dust repair the tiles were made with.
    made_with: Option<Arc<SharedRepair>>,
    /// The tiles are of an earlier dust edit, made with this repair: the next job drops those
    /// the edits since reach.
    since: Option<Arc<SharedRepair>>,
    /// The full render's size, pixels (oriented as shown).
    size: (usize, usize),
    tiles: HashMap<TileId, Tile>,
    /// A worker job is rendering tiles.
    pub busy: bool,
    /// Drawn without overlays (a "before"'s): keeps nothing for them.
    bare: bool,
}

impl Tiles {
    /// Tiles drawn without overlays.
    pub fn bare() -> Tiles {
        Tiles {
            bare: true,
            ..Tiles::default()
        }
    }

    /// Starts over for render `key` of an image `size` pixels; nothing changes when it is
    /// the key the tiles already are of.
    pub fn reset(&mut self, key: u64, size: (usize, usize)) {
        if self.key != key || self.size != size {
            self.key = key;
            self.size = size;
            self.base = 0;
            self.made_with = None;
            self.since = None;
            self.tiles.clear();
        }
    }

    /// [`Tiles::reset`], except that a new `key` whose `base` (the key without the dust edits,
    /// worked out only when the key changed) is the tiles' keeps them: the next job drops only
    /// those the edits reach.
    pub fn reset_keeping(&mut self, key: u64, size: (usize, usize), base: impl FnOnce() -> u64) {
        if self.key == key && self.size == size {
            return;
        }
        let base = base();
        let keep = self.size == size && self.base == base && !self.tiles.is_empty();
        match self.made_with.clone().filter(|_| keep) {
            Some(r) => {
                self.key = key;
                // Still the repair the tiles were made with when an earlier change is pending.
                self.since = self.since.take().or(Some(r));
            }
            None => self.reset(key, size),
        }
        self.base = base;
    }

    pub fn key(&self) -> u64 {
        self.key
    }

    pub fn size(&self) -> (usize, usize) {
        self.size
    }

    pub fn get(&self, id: TileId) -> Option<&Tile> {
        self.tiles.get(&id)
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    /// Of `wanted`, the tiles not yet rendered or lacking an overlay `want` asks for, at most a
    /// batch.
    /// While tiles of an earlier dust edit wait for their check, every wanted tile is.
    pub fn missing(&self, wanted: &[TileId], want: Overlays) -> Vec<TileId> {
        let check = self.since.is_some();
        wanted
            .iter()
            .filter(|t| check || self.tiles.get(t).is_none_or(|t| !t.made.covers(want)))
            .take(BATCH)
            .copied()
            .collect()
    }

    /// Takes in a job's result when it is of the current key; tiles out of `keep` go first
    /// when there are more than `most` (`Performance::tiles_kept`), and let go of the pixels
    /// kept for their clip maps.
    pub fn land(&mut self, done: TileJobDone, keep: &[TileId], most: usize) {
        self.busy = false;
        if done.key != self.key {
            return;
        }
        if done.checked {
            for id in &done.dropped {
                self.tiles.remove(id);
            }
            self.since = None;
        }
        if done.repair.is_some() {
            self.made_with = done.repair;
        }
        self.tiles.extend(done.tiles);
        if self.tiles.len() > most {
            self.tiles.retain(|id, _| keep.contains(id));
        }
        for (_, t) in self.tiles.iter().filter(|(id, _)| !keep.contains(id)) {
            if let Some(c) = &t.clip {
                c.forget();
            }
        }
    }

    /// A job rendering `ids` of the full scan `linear` under `input` (at scale 1, or only
    /// adding the overlays `want` asks for to those already rendered), as of render `key`,
    /// with the dust repair from `repairs`.
    pub fn job(
        &self,
        linear: Arc<Image>,
        input: RenderInput,
        ids: Vec<TileId>,
        want: Overlays,
        repairs: &RepairCache,
    ) -> TileJob {
        let have = ids
            .into_iter()
            .map(|id| (id, self.tiles.get(&id).cloned()))
            .collect();
        TileJob {
            key: self.key,
            size: self.size,
            linear,
            input,
            have,
            want,
            bare: self.bare,
            repairs: repairs.clone(),
            since: self
                .since
                .clone()
                .map(|r| (r, self.tiles.keys().copied().collect())),
        }
    }
}

/// Tiles to render on a worker.
pub struct TileJob {
    key: u64,
    size: (usize, usize),
    linear: Arc<Image>,
    input: RenderInput,
    /// The tiles to make, with what there is of each.
    have: Vec<(TileId, Option<Tile>)>,
    want: Overlays,
    bare: bool,
    repairs: RepairCache,
    /// The repair the kept tiles were made with, when an edit since may reach them, and the
    /// ids of all the kept tiles.
    since: Option<(Arc<SharedRepair>, Vec<TileId>)>,
}

/// What a [`TileJob`] made.
pub struct TileJobDone {
    key: u64,
    tiles: Vec<(TileId, Tile)>,
    /// The whole-scan repair the tiles were made with.
    repair: Option<Arc<SharedRepair>>,
    /// The kept tiles were checked against an edit: these it reaches go.
    checked: bool,
    dropped: Vec<TileId>,
}

impl TileJob {
    /// Renders the tiles, several at once on the worker pool, through the viewer's display
    /// conversion.
    pub fn run(self) -> TileJobDone {
        let linear = &self.linear;
        // The whole-scan repair, found once, when a tile is rendered, gets the dust overlay or
        // is checked against an edit.
        let needs =
            self.want.dust || self.since.is_some() || self.have.iter().any(|(_, t)| t.is_none());
        let shared = self.input.repair_key().and_then(|k| {
            if needs {
                self.repairs
                    .scan_repair(linear, &self.input.setting, self.input.dpi)
            } else {
                self.repairs.get(linear, &k)
            }
        });
        // The kept tiles a dust edit since they were made reaches: all of them when the
        // repairs cannot be compared.
        let checked = self.since.is_some();
        let dropped: Vec<TileId> = match &self.since {
            None => Vec::new(),
            Some((before, kept)) => {
                let rects = shared.as_ref().and_then(|now| {
                    let i = &self.input;
                    now.changed_output(before, &i.setting, i.dark, i.dpi)
                });
                kept.iter()
                    .copied()
                    .filter(|&id| {
                        let t = tile_rect(self.size, id);
                        rects
                            .as_ref()
                            .is_none_or(|rs| rs.iter().any(|&r| meet(r, t)))
                    })
                    .collect()
            }
        };
        let maker = TileMaker {
            linear,
            input: &self.input,
            shared: shared.as_deref(),
            size: self.size,
            keep_clip: !self.bare,
        };
        let want = self.want;
        let have: Vec<_> = self
            .have
            .into_iter()
            .map(|(id, t)| (id, t.filter(|_| !dropped.contains(&id))))
            .collect();
        let tiles = flexdrum_pool::map(have, |(id, have)| {
            (id, maker.make(tile_rect(maker.size, id), have, want))
        });
        TileJobDone {
            key: self.key,
            tiles,
            repair: shared,
            checked,
            dropped,
        }
    }
}

/// Whether two rects share a pixel.
fn meet(a: Rect, b: Rect) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

/// The rect a tile's pictures cover: `rect` with a pixel more of the picture on every side,
/// and how many pixels each side (left, top, right, bottom) still lacks at the image's edges.
/// The viewer draws only `rect`; the ring lets the GPU's bilinear filter at the tile's edge
/// blend with the neighbouring tile's pixels, not with whatever the texture atlas holds there.
fn apron(rect: Rect, size: (usize, usize)) -> (Rect, [usize; 4]) {
    let outer = tile::grow(rect, 1, size);
    let lack = [
        1 - (rect.0 - outer.0),
        1 - (rect.1 - outer.1),
        1 - (outer.0 + outer.2 - rect.0 - rect.2),
        1 - (outer.1 + outer.3 - rect.1 - rect.3),
    ];
    (outer, lack)
}

/// `data`, `w` x `h` pixels of `ch` values, with its edge pixels repeated outward `lack`
/// (left, top, right, bottom) times.
fn pad<T: Copy>(data: &[T], (w, h): (usize, usize), ch: usize, lack: [usize; 4]) -> Vec<T> {
    let [l, t, r, b] = lack;
    let mut out = Vec::with_capacity((w + l + r) * (h + t + b) * ch);
    for y in 0..h + t + b {
        let row = &data[y.saturating_sub(t).min(h - 1) * w * ch..][..w * ch];
        for _ in 0..l {
            out.extend_from_slice(&row[..ch]);
        }
        out.extend_from_slice(row);
        for _ in 0..r {
            out.extend_from_slice(&row[(w - 1) * ch..]);
        }
    }
    out
}

fn pad_image(img: Image, lack: [usize; 4]) -> Image {
    if lack == [0; 4] {
        return img;
    }
    Image {
        width: img.width + lack[0] + lack[2],
        height: img.height + lack[1] + lack[3],
        data: pad(&img.data, (img.width, img.height), 3, lack),
    }
}

fn pad_rgba(img: image::RgbaImage, lack: [usize; 4]) -> image::RgbaImage {
    if lack == [0; 4] {
        return img;
    }
    let (w, h) = (img.width() as usize, img.height() as usize);
    let data = pad(img.as_raw(), (w, h), 4, lack);
    let (w, h) = (w + lack[0] + lack[2], h + lack[1] + lack[3]);
    image::RgbaImage::from_raw(w as u32, h as u32, data).expect("padded size")
}

#[cfg(test)]
thread_local! {
    /// Tiles developed by [`TileMaker::make`] on this thread.
    static TILE_DEVELOPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What a tile is made from.
struct TileMaker<'a> {
    linear: &'a Image,
    /// At scale 1.
    input: &'a RenderInput,
    /// The whole-scan dust repair; None when the setting repairs nothing.
    shared: Option<&'a SharedRepair>,
    /// The full render's size.
    size: (usize, usize),
    /// Keep a new tile's developed pixels for a clip map made later.
    keep_clip: bool,
}

impl TileMaker<'_> {
    /// The tile at `rect`: `have` or a new render, with the overlays `want` asks for that it
    /// lacks. Its pictures cover [`apron`]: `rect` and a pixel around it, the image's edge
    /// pixels repeated where it has none.
    fn make(&self, rect: Rect, have: Option<Tile>, want: Overlays) -> Tile {
        let (outer, lack) = apron(rect, self.size);
        let clipping = want.shadows || want.highlights;
        let develop = || {
            crate::perf::count(crate::perf::Work::TileDeveloped);
            #[cfg(test)]
            TILE_DEVELOPS.with(|n| n.set(n.get() + 1));
            let (img, gray) = tile::develop_rect(
                self.linear,
                &self.input.setting,
                self.input.dark,
                self.input.dpi,
                self.shared.map(|r| &r.patch),
                outer,
            );
            self.input.picture(pad_image(img, lack), gray)
        };
        let mut t = have.unwrap_or_else(|| {
            let (image, out) = develop();
            Tile {
                image,
                clip: (self.keep_clip || clipping).then(|| out.clip()),
                shadows: None,
                highlights: None,
                dust: None,
                made: Overlays::default(),
            }
        });
        let map = clipping.then(|| {
            t.clip
                .as_ref()
                .and_then(|c| c.try_get())
                .unwrap_or_else(|| {
                    // Its developed pixels were let go (it left the view): develop it again.
                    let lazy = develop().1.clip();
                    let map = lazy.get();
                    t.clip = Some(lazy);
                    map
                })
        });
        let clip = |hi: bool| map.as_ref().filter(|m| m.any(hi)).map(|m| m.overlay(hi));
        if want.shadows && !t.made.shadows {
            t.shadows = clip(false);
        }
        if want.highlights && !t.made.highlights {
            t.highlights = clip(true);
        }
        if want.dust && !t.made.dust {
            t.dust = self
                .shared
                .and_then(|r| dust_rgba(r, &self.input.setting, self.size, outer))
                .map(|d| render::new_image(pad_rgba(d, lack)));
        }
        t.made = t.made.or(want);
        t
    }
}

/// The part `rect` of the dust mask overlay of a full render `size` pixels, from the whole
/// scan's mask; None when it marks nothing there.
fn dust_rgba(
    r: &SharedRepair,
    s: &ImageSetting,
    size: (usize, usize),
    rect: Rect,
) -> Option<image::RgbaImage> {
    // The overlay grows each mark by a pixel, so it reads one pixel past the rect.
    let grown = tile::grow(rect, 1, size);
    let m = tile::mask_rect(r, s, grown);
    if m.marked() == 0 {
        return None;
    }
    let (x, y) = ((rect.0 - grown.0) as u32, (rect.1 - grown.1) as u32);
    let full = render::dust_rgba(&m);
    Some(image::imageops::crop_imm(&full, x, y, rect.2 as u32, rect.3 as u32).to_image())
}

/// Pixels of tile `id` in an image `size` pixels: TILE square, cut short at the right and
/// bottom edges.
pub fn tile_rect(size: (usize, usize), (tx, ty): TileId) -> Rect {
    let (x, y) = (tx as usize * TILE, ty as usize * TILE);
    (
        x,
        y,
        TILE.min(size.0.saturating_sub(x)),
        TILE.min(size.1.saturating_sub(y)),
    )
}

/// x, y, w, h in points.
pub type Area = (f32, f32, f32, f32);

/// `v` points moved onto the nearest device pixel of a screen of `scale` pixels a point.
pub fn snap(v: f32, scale: f32) -> f32 {
    (v * scale).round() / scale
}

/// Where tile `rect` of a full render `full` pixels goes over the image drawn at `at` on a
/// screen of `scale` pixels a point (`at` relative to a box whose origin is on a device
/// pixel): the cell it fills, its edges on device pixels so neighbouring tiles share them (no
/// gap, no overlap), and the box its picture ([`apron`]: a pixel more each side) is drawn in,
/// so that the tile's own pixels fill the cell exactly. None when the cell is empty.
pub fn place(full: (usize, usize), rect: Rect, at: Area, scale: f32) -> Option<(Area, Area)> {
    let (x, y, w, h) = at;
    let (kx, ky) = (w / full.0 as f32, h / full.1 as f32);
    let snap = |v: f32| snap(v, scale);
    let (l, r) = (
        snap(x + rect.0 as f32 * kx),
        snap(x + (rect.0 + rect.2) as f32 * kx),
    );
    let (t, b) = (
        snap(y + rect.1 as f32 * ky),
        snap(y + (rect.1 + rect.3) as f32 * ky),
    );
    if r <= l || b <= t {
        return None;
    }
    let (sx, sy) = ((r - l) / rect.2 as f32, (b - t) / rect.3 as f32);
    Some((
        (l, t, r - l, b - t),
        (l - sx, t - sy, r - l + 2.0 * sx, b - t + 2.0 * sy),
    ))
}

/// The tiles covering `part` (x0, y0, x1, y1 in 0..1 of an image `size` pixels), those
/// nearest its center first.
pub fn visible_tiles(size: (usize, usize), part: (f32, f32, f32, f32)) -> Vec<TileId> {
    if size.0 == 0 || size.1 == 0 || part.2 <= part.0 || part.3 <= part.1 {
        return Vec::new();
    }
    let cols = size.0.div_ceil(TILE) as u32;
    let rows = size.1.div_ceil(TILE) as u32;
    let first = |f: f32, n: usize, count: u32| {
        (((f * n as f32) / TILE as f32).max(0.0) as u32).min(count - 1)
    };
    let (c0, r0) = (first(part.0, size.0, cols), first(part.1, size.1, rows));
    let c1 = (((part.2 * size.0 as f32) / TILE as f32).ceil() as u32).clamp(c0 + 1, cols);
    let r1 = (((part.3 * size.1 as f32) / TILE as f32).ceil() as u32).clamp(r0 + 1, rows);
    let center = (
        (part.0 + part.2) / 2.0 * size.0 as f32,
        (part.1 + part.3) / 2.0 * size.1 as f32,
    );
    let mut out: Vec<TileId> = (r0..r1)
        .flat_map(|r| (c0..c1).map(move |c| (c, r)))
        .collect();
    let dist = |&(c, r): &TileId| {
        let (x, y) = (
            (c as f32 + 0.5) * TILE as f32,
            (r as f32 + 0.5) * TILE as f32,
        );
        (x - center.0).powi(2) + (y - center.1).powi(2)
    };
    out.sort_by(|a, b| dist(a).total_cmp(&dist(b)));
    out
}

/// The tiles one tile past `part` all round (see [`visible_tiles`]) that are not in it,
/// nearest its center first: rendered ahead, so a pan finds them ready.
pub fn ring_tiles(size: (usize, usize), part: (f32, f32, f32, f32)) -> Vec<TileId> {
    if size.0 == 0 || size.1 == 0 {
        return Vec::new();
    }
    let (dx, dy) = (TILE as f32 / size.0 as f32, TILE as f32 / size.1 as f32);
    let grown = (
        (part.0 - dx).max(0.0),
        (part.1 - dy).max(0.0),
        (part.2 + dx).min(1.0),
        (part.3 + dy).min(1.0),
    );
    let shown = visible_tiles(size, part);
    visible_tiles(size, grown)
        .into_iter()
        .filter(|t| !shown.contains(t))
        .collect()
}

/// Whether an image shown `shown` points wide, from a working copy `view` pixels wide of a
/// full render `full` pixels wide, on a screen of `scale` pixels per point, needs tiles: the
/// screen shows more pixels than the working copy has, and the full render has more.
pub fn wants_tiles(shown: f32, view: usize, full: usize, scale: f32) -> bool {
    full > view && shown * scale > view as f32 * 1.01
}

/// The part of an image drawn at `rect` (x, y, w, h, points) that a viewer `size` points
/// shows: x0, y0, x1, y1 in 0..1 of the image. None when none of it shows.
pub fn visible_part(size: (f32, f32), rect: (f32, f32, f32, f32)) -> Option<(f32, f32, f32, f32)> {
    let (x, y, w, h) = rect;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let part = (
        ((0.0 - x) / w).clamp(0.0, 1.0),
        ((0.0 - y) / h).clamp(0.0, 1.0),
        ((size.0 - x) / w).clamp(0.0, 1.0),
        ((size.1 - y) / h).clamp(0.0, 1.0),
    );
    (part.2 > part.0 && part.3 > part.1).then_some(part)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::Performance;
    use crate::render::ViewColor;
    use flexdrum_imaging::develop::{self, Dust, DustDetector, Film, develop};
    use flexdrum_imaging::document::ScanDocument;
    use flexdrum_imaging::dust_edits::{DustEdits, Mode, Stroke};
    use flexdrum_imaging::settings::ImageDescription;
    use flexdrum_imaging::workflow::default_setting;

    /// A ramp from black to blown with grain and dark specks.
    fn scan(w: usize, h: usize) -> Image {
        let mut img = Image::new(w, h);
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for y in 0..h {
            for x in 0..w {
                let base = 21000.0 * x as f32 / w as f32 - 3000.0 + 600.0 * y as f32 / h as f32;
                for c in 0..3 {
                    seed = seed
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    let grain = (seed >> 40) as f32 / (1u64 << 24) as f32 * 200.0 - 100.0;
                    img.data[(y * w + x) * 3 + c] = (base + grain).clamp(0.0, 16383.0) as u16;
                }
            }
        }
        for (cx, cy) in [(30, 20), (70, 50), (110, 85), (45, 95), (130, 30)] {
            for y in cy - 2..=cy + 2 {
                for x in cx - 2..=cx + 2 {
                    for c in 0..3 {
                        img.data[(y * w + x) * 3 + c] /= 6;
                    }
                }
            }
        }
        img
    }

    fn setting(detector: DustDetector, rotation: i64, mirror: bool, skew: f32) -> ImageSetting {
        let mut s = default_setting(Film::Positive);
        develop::set_dust(
            &mut s,
            &Dust {
                on: true,
                level: 60,
                grain: false,
                detector,
                fill: None,
            },
        );
        develop::set_dust_edits(
            &mut s,
            Some(&DustEdits {
                width: 160,
                height: 120,
                strokes: vec![Stroke {
                    mode: Mode::Add,
                    radius: 3.0,
                    points: vec![(20.0, 60.0), (90.0, 70.0)],
                }],
            }),
        );
        develop::set_skew(&mut s, skew);
        s.description = Some(ImageDescription {
            rotation: Some(rotation),
            mirror: Some(mirror),
            ..Default::default()
        });
        s
    }

    /// What the tests' tiles render from: a scan at 2400 dpi with a dark noise level of 2.
    fn render_input(s: &ImageSetting, color: &ViewColor) -> RenderInput {
        RenderInput {
            setting: s.clone(),
            dark: 2.0,
            dpi: 2400.0,
            scale: 1.0,
            color: color.clone(),
        }
    }

    fn bytes(img: &RenderImage) -> Vec<u8> {
        img.as_bytes(0).expect("one frame").to_vec()
    }

    /// `rect` of a BGRA picture `width` pixels wide.
    fn crop(px: &[u8], width: usize, (x, y, w, h): Rect) -> Vec<u8> {
        (y..y + h)
            .flat_map(|row| &px[(row * width + x) * 4..(row * width + x + w) * 4])
            .copied()
            .collect()
    }

    /// Every tile's picture and overlays equal the matching part of the full-size render's,
    /// a pixel past the tile on every side (the image's edge pixels repeated past its edges),
    /// in every orientation and skewed, on an unmanaged display and through the viewer's joined
    /// transform to a P3 one: so tiles side by side meet as the whole render does.
    #[test]
    fn tile_overlays_equal_the_full_size_overlays() {
        use flexdrum_imaging::icc::{ColorOptions, DisplayProfile, InputProfile, OutputSpace};
        let linear = scan(160, 120);
        let p3 = flexdrum_imaging::icc::output_profile(OutputSpace::DisplayP3).unwrap();
        let managed = ViewColor {
            color: ColorOptions {
                input: Some(Arc::new(InputProfile::approximate())),
                ..ColorOptions::default()
            },
            format: flexdrum_imaging::export::Format::Tiff,
            display: Some(Arc::new(DisplayProfile::from_icc(p3.to_vec()).unwrap())),
            accuracy: Default::default(),
        };
        let all = Overlays {
            shadows: true,
            highlights: true,
            dust: true,
        };
        for (color, detector) in [ViewColor::unmanaged(), managed]
            .into_iter()
            .flat_map(|c| [DustDetector::Classic, DustDetector::Auto].map(|d| (c.clone(), d)))
        {
            for (rotation, mirror, skew) in [(0, false, 0.0), (1, true, 0.0), (3, false, 3.5)] {
                let what = format!(
                    "{detector:?} r{rotation} m{mirror} skew {skew} managed {}",
                    color.display.is_some()
                );
                let s = setting(detector, rotation, mirror, skew);
                let whole = develop(&linear, &s, 2.0, 2400.0, true);
                let size = (whole.image.width, whole.image.height);
                let source = develop::color_source(&s);
                let (shown, out) = color.show(whole.image, source, whole.gray);
                let clip = out.clip().get();
                let mask = whole.dust.expect("the setting repairs");
                assert!(mask.marked() > 0, "{what}");
                // The whole render with a ring of its edge pixels, so a tile's rect plus its
                // apron is the same rect, a pixel wider each side, of this.
                let ring = |px: Vec<u8>| pad(&px, size, 4, [1; 4]);
                let full = [
                    (ring(bytes(&shown)), "picture"),
                    (ring(clip.rgba(false).into_raw()), "shadows"),
                    (ring(clip.rgba(true).into_raw()), "highlights"),
                    (ring(render::dust_rgba(&mask).into_raw()), "dust"),
                ];
                for (px, name) in &full[1..] {
                    assert!(px.iter().any(|&b| b != 0), "{what}: no {name} to compare");
                }
                let shared = tile::shared_repair(&linear, &s, 2400.0).unwrap();
                let input = render_input(&s, &color);
                let maker = TileMaker {
                    linear: &linear,
                    input: &input,
                    shared: Some(&shared),
                    size,
                    keep_clip: true,
                };
                let side = 48;
                for ty in (0..size.1).step_by(side) {
                    for tx in (0..size.0).step_by(side) {
                        let r = (tx, ty, side.min(size.0 - tx), side.min(size.1 - ty));
                        let t = maker.make(r, None, all);
                        let outer = (r.0, r.1, r.2 + 2, r.3 + 2);
                        let empty = vec![0; outer.2 * outer.3 * 4];
                        let parts = [
                            Some(bytes(&t.image)),
                            t.shadows.as_deref().map(bytes),
                            t.highlights.as_deref().map(bytes),
                            t.dust.as_deref().map(bytes),
                        ];
                        for (part, (px, name)) in parts.into_iter().zip(&full) {
                            let want = crop(px, size.0 + 2, outer);
                            let got = part.unwrap_or_else(|| empty.clone());
                            assert!(got == want, "{what}: {name} of tile {r:?}");
                        }
                    }
                }
            }
        }
    }

    /// The working copy rendered at full size and the tiles, made from one [`RenderInput`] and
    /// one [`RepairCache`], are the same pixels: picture, clipping and dust overlays. The tiles'
    /// first job keeps the whole-scan repair beside the view's, the next ones reuse it, and
    /// overlays added later keep each tile's picture.
    #[test]
    fn the_view_and_its_tiles_render_through_one_assembly() {
        use flexdrum_imaging::document::SourceInfo;
        use flexdrum_imaging::settings::ScanMetadata;
        let s = setting(DustDetector::Classic, 1, false, 0.0);
        let meta = ScanMetadata {
            format_version: 1,
            encoding: flexdrum_imaging::document::ENCODING_SQRT16.into(),
            dpi: 2400.0,
            software: flexdrum_imaging::document::SOFTWARE.into(),
            scanner: None,
            serial: None,
            frame_name: None,
            take: None,
            field_width_cm: None,
            integration_time: None,
            dark_std_dev: Some(2.0),
            white_target: None,
            extra: Default::default(),
        };
        let source =
            SourceInfo::scanner_848(2400.0, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE);
        let mut linear = scan(160, 120);
        // Wider than a tile: the ramp again to the right.
        linear = Image {
            width: 160 * 4,
            height: 120,
            data: (0..120)
                .flat_map(|y| (0..4).flat_map(move |_| y * 160 * 3..(y + 1) * 160 * 3))
                .map(|i| linear.data[i])
                .collect(),
        };
        let doc = Arc::new(ScanDocument::new(linear, 2400.0, s.clone(), meta, source));
        let input = RenderInput::new(&doc, s, ViewColor::unmanaged(), 1.0);
        let repairs = RepairCache::default();
        let whole = render::render_view(&doc.image.load().unwrap(), &input, (true, true), &repairs);
        let size = {
            let z = whole.image.size(0);
            (i32::from(z.width) as usize, i32::from(z.height) as usize)
        };
        assert_eq!(
            size,
            tile::output_size(&doc.image.load().unwrap(), &input.setting, doc.dpi)
        );
        let ring =
            |img: Option<&Arc<RenderImage>>| pad(&bytes(img.expect("made")), size, 4, [1; 4]);
        let full = [
            (ring(Some(&whole.image)), "picture"),
            (ring(whole.clipping.shadows.as_ref()), "shadows"),
            (ring(whole.clipping.highlights.as_ref()), "highlights"),
            (ring(whole.dust.as_ref().map(|d| &d.image)), "dust"),
        ];
        for (px, name) in &full[1..] {
            assert!(px.iter().any(|&b| b != 0), "no {name} to compare");
        }

        let key = input.repair_key().unwrap();
        let ids = visible_tiles(size, (0.0, 0.0, 1.0, 1.0));
        assert!(ids.len() > 1);
        let mut tiles = Tiles::default();
        tiles.reset(1, size);
        let none = Overlays::default();
        let job = tiles.job(
            doc.image.load().unwrap(),
            input.clone(),
            ids.clone(),
            none,
            &repairs,
        );
        assert!(
            repairs
                .get::<SharedRepair>(&doc.image.load().unwrap(), &key)
                .is_none()
        );
        tiles.land(job.run(), &ids, Performance::default().tiles_kept());
        let shared = repairs
            .get::<SharedRepair>(&doc.image.load().unwrap(), &key)
            .unwrap();
        assert!(
            repairs
                .get::<develop::Repaired>(&doc.image.load().unwrap(), &key)
                .is_some()
        );

        let all = Overlays {
            shadows: true,
            highlights: true,
            dust: true,
        };
        let plain: Vec<Tile> = ids
            .iter()
            .map(|id| tiles.get(*id).unwrap().clone())
            .collect();
        let job = tiles.job(
            doc.image.load().unwrap(),
            input.clone(),
            ids.clone(),
            all,
            &repairs,
        );
        tiles.land(job.run(), &ids, Performance::default().tiles_kept());
        assert!(Arc::ptr_eq(
            &repairs
                .get::<SharedRepair>(&doc.image.load().unwrap(), &key)
                .unwrap(),
            &shared
        ));
        for (id, was) in ids.iter().zip(plain) {
            let t = tiles.get(*id).unwrap();
            assert!(Arc::ptr_eq(&t.image, &was.image), "{id:?} kept its picture");
            let r = tile_rect(size, *id);
            let outer = (r.0, r.1, r.2 + 2, r.3 + 2);
            let empty = vec![0; outer.2 * outer.3 * 4];
            let parts = [
                Some(bytes(&t.image)),
                t.shadows.as_deref().map(bytes),
                t.highlights.as_deref().map(bytes),
                t.dust.as_deref().map(bytes),
            ];
            for (part, (px, name)) in parts.into_iter().zip(&full) {
                let want = crop(px, size.0 + 2, outer);
                assert!(
                    part.unwrap_or_else(|| empty.clone()) == want,
                    "{name} of {id:?}"
                );
            }
        }
    }

    /// A tile asked for an overlay it lacks keeps its picture and gets the overlay; one with
    /// nothing to show is made once.
    #[test]
    fn overlays_are_added_to_rendered_tiles_once() {
        let linear = scan(160, 120);
        let color = ViewColor::unmanaged();
        let s = setting(DustDetector::Classic, 0, false, 0.0);
        let shared = tile::shared_repair(&linear, &s, 2400.0).unwrap();
        let input = render_input(&s, &color);
        let maker = TileMaker {
            linear: &linear,
            input: &input,
            shared: Some(&shared),
            size: (160, 120),
            keep_clip: true,
        };
        let none = Overlays::default();
        let dust = Overlays { dust: true, ..none };
        let r = (0, 48, 48, 48);
        let t = maker.make(r, None, none);
        assert!(t.dust.is_none() && t.made.covers(none) && !t.made.covers(dust));
        let with = maker.make(r, Some(t.clone()), dust);
        assert!(Arc::ptr_eq(&with.image, &t.image));
        assert!(with.dust.is_some() && with.made.covers(dust));
        // The ramp's dark left end is clipped, its right end is not black.
        let lo = Overlays {
            shadows: true,
            ..none
        };
        let right = maker.make((112, 0, 48, 48), None, lo);
        assert!(right.shadows.is_none() && right.made.covers(lo));
        // A tile rendered with no clipping overlay gets its clip map from the pixels it kept
        // when one is switched on, without developing again: the same as a tile rendered with
        // it. Once it lets go of them (out of view), it develops again.
        let develops = || TILE_DEVELOPS.with(|n| n.get());
        let left = (0, 0, 48, 48);
        let plain = maker.make(left, None, none);
        let n = develops();
        let late = maker.make(left, Some(plain.clone()), lo);
        assert_eq!(develops(), n);
        let fresh = maker.make(left, None, lo);
        assert_eq!(
            late.shadows.as_deref().map(bytes),
            fresh.shadows.as_deref().map(bytes)
        );
        assert!(late.shadows.is_some());
        let gone = maker.make(left, None, none);
        gone.clip.as_ref().unwrap().forget();
        let n = develops();
        let again = maker.make(left, Some(gone), lo);
        assert_eq!(develops(), n + 1);
        assert_eq!(
            again.shadows.as_deref().map(bytes),
            fresh.shadows.as_deref().map(bytes)
        );
        // Tiles drawn without overlays keep nothing for them.
        let bare = TileMaker {
            keep_clip: false,
            ..maker
        };
        assert!(bare.make(left, None, none).clip.is_none());
        let tiles = Tiles {
            key: 1,
            size: (160, 120),
            tiles: HashMap::from([((2, 0), right)]),
            ..Tiles::default()
        };
        assert!(tiles.missing(&[(2, 0)], lo).is_empty());
        assert_eq!(tiles.missing(&[(2, 0)], dust), [(2, 0)]);
    }

    /// A dust edit keeps the tiles it does not reach: only those near a stroke are made again,
    /// and every tile is then the one a fresh render makes. A change besides the edits
    /// starts over.
    #[test]
    fn a_dust_edit_keeps_the_tiles_it_does_not_reach() {
        use flexdrum_imaging::dust_edits::{DustEdits, Mode, Stroke};
        let (w, h) = (1300, 1100);
        let linear = Arc::new(scan(w, h));
        let color = ViewColor::unmanaged();
        let none = Overlays::default();
        let ids: Vec<TileId> = (0..3).flat_map(|y| (0..3).map(move |x| (x, y))).collect();
        let render = |tiles: &mut Tiles, s: &ImageSetting, repairs: &RepairCache| {
            let mut dropped = Vec::new();
            loop {
                let missing = tiles.missing(&ids, none);
                if missing.is_empty() {
                    return dropped;
                }
                let done = tiles
                    .job(
                        linear.clone(),
                        render_input(s, &color),
                        missing,
                        none,
                        repairs,
                    )
                    .run();
                dropped.extend(done.dropped.iter().copied());
                tiles.land(done, &ids, 100);
            }
        };
        for detector in [DustDetector::Classic, DustDetector::Auto] {
            let mut s = setting(detector, 0, false, 0.0);
            let repairs = RepairCache::default();
            let mut tiles = Tiles::default();
            tiles.reset_keeping(1, (w, h), || 7);
            render(&mut tiles, &s, &repairs);
            let first = tiles.get((2, 2)).unwrap().image.clone();
            let edits = DustEdits {
                width: w,
                height: h,
                strokes: vec![Stroke {
                    mode: Mode::Add,
                    radius: 5.0,
                    points: vec![(100.0, 100.0), (130.0, 110.0)],
                }],
            };
            develop::set_dust_edits(&mut s, Some(&edits));
            tiles.reset_keeping(2, (w, h), || 7);
            assert_eq!(tiles.tiles.len(), 9, "{detector:?}: kept while checked");
            // The tile under the stroke, and those its fill reaches through crowded marks.
            let dropped = render(&mut tiles, &s, &repairs);
            assert!(dropped.contains(&(0, 0)), "{detector:?}: {dropped:?}");
            assert!(dropped.len() <= 4, "{detector:?}: {dropped:?}");
            assert!(Arc::ptr_eq(&tiles.get((2, 2)).unwrap().image, &first));
            let mut fresh = Tiles::default();
            fresh.reset_keeping(2, (w, h), || 7);
            render(&mut fresh, &s, &RepairCache::default());
            for &id in &ids {
                let (a, b) = (tiles.get(id).unwrap(), fresh.get(id).unwrap());
                assert!(
                    bytes(&a.image) == bytes(&b.image),
                    "{detector:?}: tile {id:?}"
                );
            }
            // Another change (its base key differs) starts over.
            tiles.reset_keeping(3, (w, h), || 8);
            assert!(tiles.is_empty());
        }
    }

    /// Tiles placed over an image at any zoom, pan and screen scale meet edge to edge on
    /// device pixels, and the part of each picture GPUI draws in the cell (whole texels of the
    /// picture box, as `Window::paint_image` picks them) is exactly the tile's own pixels.
    #[test]
    fn placed_tiles_meet_on_device_pixels_and_fill_their_cells_exactly() {
        let full: (usize, usize) = (4771, 5384);
        for scale in [1.0f32, 1.5, 2.0] {
            for (x, y, k) in [
                (-7391.0, -9440.0, 4.0),
                (-1234.37, -987.61, 2.731),
                (13.3, -2000.7, 1.37),
                (-30000.5, -41000.25, 8.6),
            ] {
                // The working copy's rounding leaves the two axes' scales a little apart.
                let at = (x, y, full.0 as f32 * k, full.1 as f32 * k * 1.0004);
                let what = format!("scale {scale} at {at:?}");
                let dev = |v: f32| v * scale;
                let on_pixel = |v: f32| (dev(v) - dev(v).round()).abs() < 1e-3;
                let cols = full.0.div_ceil(TILE) as u32;
                let rows = full.1.div_ceil(TILE) as u32;
                let place_of = |c, r| place(full, tile_rect(full, (c, r)), at, scale).unwrap();
                for r in 0..rows {
                    for c in 0..cols {
                        let (cell, pic) = place_of(c, r);
                        let rect = tile_rect(full, (c, r));
                        for v in [cell.0, cell.1, cell.0 + cell.2, cell.1 + cell.3] {
                            assert!(on_pixel(v), "{what}: tile {c},{r} edge {v}");
                        }
                        if c + 1 < cols {
                            let (next, _) = place_of(c + 1, r);
                            let (a, b) = (dev(cell.0 + cell.2).round(), dev(next.0).round());
                            assert_eq!(a, b, "{what}: tile {c},{r} right");
                        }
                        if r + 1 < rows {
                            let (next, _) = place_of(c, r + 1);
                            let (a, b) = (dev(cell.1 + cell.3).round(), dev(next.1).round());
                            assert_eq!(a, b, "{what}: tile {c},{r} bottom");
                        }
                        // GPUI's sub-texture of a picture `n` texels across.
                        let texels = |off: f32, len: f32, plo: f32, plen: f32, n: usize| {
                            let n = n as f32;
                            (
                                ((off - plo) / plen * n).round() as usize,
                                (len / plen * n).round() as usize,
                            )
                        };
                        let tx = texels(cell.0, cell.2, pic.0, pic.2, rect.2 + 2);
                        let ty = texels(cell.1, cell.3, pic.1, pic.3, rect.3 + 2);
                        assert_eq!((tx, ty), ((1, rect.2), (1, rect.3)), "{what}: {c},{r}");
                    }
                }
                // The cells span the image as drawn, to the nearest device pixel.
                let (first, _) = place_of(0, 0);
                let (last, _) = place_of(cols - 1, rows - 1);
                assert!((dev(first.0) - dev(at.0)).abs() <= 0.5, "{what}");
                assert!(
                    (dev(last.1 + last.3) - dev(at.1 + at.3)).abs() <= 0.5,
                    "{what}"
                );
            }
        }
    }

    #[test]
    fn aprons_repeat_the_image_edge() {
        let size = (1300, 600);
        assert_eq!(
            apron((512, 0, 512, 512), size),
            ((511, 0, 514, 513), [0, 1, 0, 0])
        );
        assert_eq!(
            apron(tile_rect(size, (2, 1)), size),
            ((1023, 511, 277, 89), [0, 0, 1, 1])
        );
        // A 2 x 2 picture of 1-channel pixels, a ring added on the left and bottom.
        assert_eq!(
            pad(&[1, 2, 3, 4], (2, 2), 1, [1, 0, 0, 1]),
            [1, 1, 2, 3, 3, 4, 3, 3, 4]
        );
    }

    /// Time of one tile job (a batch of 512 px tiles, rendered at once as `TileJob::run` does),
    /// Adobe RGB to a P3 display, without and with the clipping overlays. Run with
    /// `cargo test --release -p flexdrum tile_batch_time -- --ignored --nocapture`;
    /// `FLEXDRUM_INPUT_PROFILE` picks the scanner profile.
    #[test]
    #[ignore]
    fn tile_batch_time() {
        use flexdrum_imaging::icc::{ColorOptions, DisplayProfile, InputProfile, OutputSpace};
        use std::time::Instant;
        let linear = scan(4096, 2048);
        let s = default_setting(Film::Positive);
        let input = InputProfile::default_848();
        eprintln!("input profile: {}", input.name());
        let p3 = flexdrum_imaging::icc::output_profile(OutputSpace::DisplayP3).unwrap();
        let color = ViewColor {
            color: ColorOptions {
                input: Some(input),
                ..ColorOptions::default()
            },
            format: flexdrum_imaging::export::Format::Tiff,
            display: Some(Arc::new(DisplayProfile::from_icc(p3.to_vec()).unwrap())),
            accuracy: Default::default(),
        };
        let size = (linear.width, linear.height);
        let input = render_input(&s, &color);
        let maker = TileMaker {
            linear: &linear,
            input: &input,
            shared: None,
            size,
            keep_clip: true,
        };
        let ids: Vec<TileId> = (0..BATCH as u32).map(|i| (i % 8, i / 8)).collect();
        for (label, want) in [
            ("no overlays", Overlays::default()),
            (
                "clipping overlays on",
                Overlays {
                    shadows: true,
                    highlights: true,
                    dust: false,
                },
            ),
        ] {
            let batch =
                || flexdrum_pool::map(&ids, |&id| maker.make(tile_rect(size, id), None, want));
            batch();
            let mut ms: Vec<f64> = (0..15)
                .map(|_| {
                    let t = Instant::now();
                    batch();
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            ms.sort_by(f64::total_cmp);
            eprintln!(
                "{BATCH} tiles, {label}: median {:.1} ms, min {:.1} ms",
                ms[7], ms[0]
            );
        }
    }

    /// Time to the first view and to every tile of a 2560 x 1440 px window at 100 %, then of
    /// switching the clipping overlays on, with the tiles developed for each, on the scan
    /// `FLEXDRUM_RENDER_BENCH` names, Adobe RGB to a P3 display.
    /// Run with `cargo test --release -p flexdrum viewer_render_time -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn viewer_render_time() {
        use crate::perf::{Work, counts};
        use flexdrum_imaging::icc::{ColorOptions, DisplayProfile, InputProfile, OutputSpace};
        use std::time::Instant;
        let Some(path) = std::env::var_os("FLEXDRUM_RENDER_BENCH") else {
            eprintln!("FLEXDRUM_RENDER_BENCH is not set; skipping");
            return;
        };
        let doc = Arc::new(
            flexdrum_imaging::workflow::open_scan_file(std::path::Path::new(&path))
                .expect("the scan opens"),
        );
        let s = doc.current();
        let p3 = flexdrum_imaging::icc::output_profile(OutputSpace::DisplayP3).unwrap();
        let color = ViewColor {
            color: ColorOptions {
                input: Some(InputProfile::default_848()),
                ..ColorOptions::default()
            },
            format: flexdrum_imaging::export::Format::Tiff,
            display: Some(Arc::new(DisplayProfile::from_icc(p3.to_vec()).unwrap())),
            accuracy: Default::default(),
        };
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
        let (w, h) = (doc.image.width(), doc.image.height());
        let t = Instant::now();
        let view = Arc::new(
            doc.image
                .load()
                .unwrap()
                .downscale(Performance::default().working_side()),
        );
        let scale = view.width as f32 / w as f32;
        let repairs = RepairCache::default();
        let view_input = RenderInput::new(&doc, s.clone(), color.clone(), scale);
        let r = render::render_view(&view, &view_input, (false, false), &repairs);
        let first = ms(t);
        drop(r);
        let size = tile::output_size(&doc.image.load().unwrap(), &s, doc.dpi);
        let (pw, ph) = (2560.0 / size.0 as f32, 1440.0 / size.1 as f32);
        let part = (
            0.5 - pw / 2.0,
            0.5 - ph / 2.0,
            0.5 + pw / 2.0,
            0.5 + ph / 2.0,
        );
        let wanted = visible_tiles(size, part);
        let mut tiles = Tiles::default();
        tiles.reset(1, size);
        let mut fill = |want: Overlays| {
            let (t, n0) = (Instant::now(), counts()[Work::TileDeveloped as usize]);
            loop {
                let missing = tiles.missing(&wanted, want);
                if missing.is_empty() {
                    break;
                }
                let input = RenderInput::new(&doc, s.clone(), color.clone(), 1.0);
                let job = tiles.job(doc.image.load().unwrap(), input, missing, want, &repairs);
                tiles.land(job.run(), &wanted, Performance::default().tiles_kept());
            }
            (ms(t), counts()[Work::TileDeveloped as usize] - n0)
        };
        let (all, n) = fill(Overlays::default());
        let clip = Overlays {
            shadows: true,
            highlights: true,
            dust: false,
        };
        let (on, m) = fill(clip);
        eprintln!("scan {w} x {h}: first view {first:.0} ms");
        eprintln!(
            "{} tiles at 100 %: {all:.0} ms, {n} developed",
            wanted.len()
        );
        eprintln!("clipping overlays on: {on:.0} ms, {m} developed");
    }

    #[test]
    fn tiles_cover_the_image_and_stop_at_its_edges() {
        let size = (1300, 600);
        assert_eq!(tile_rect(size, (0, 0)), (0, 0, 512, 512));
        assert_eq!(tile_rect(size, (2, 1)), (1024, 512, 276, 88));
        let all = visible_tiles(size, (0.0, 0.0, 1.0, 1.0));
        assert_eq!(all.len(), 3 * 2);
        let covered: usize = all
            .iter()
            .map(|&id| {
                let r = tile_rect(size, id);
                r.2 * r.3
            })
            .sum();
        assert_eq!(covered, 1300 * 600);
    }

    /// Over a pan in sub-pixel steps on a screen of `scale` pixels a point, how many steps
    /// change the size (in device pixels) of the picture or of a tile, with the image's origin
    /// snapped to a device pixel as `image_rect` does or not.
    fn resizes_in_a_pan(scale: f32, snapped: bool) -> usize {
        let full = (4771, 5384);
        let (w, h) = (4771.0 * 0.731, 5384.0 * 0.731);
        let dev = |v: f32| (v * scale).round() as i64;
        let origin = |v: f32| if snapped { snap(v, scale) } else { v };
        let mut was: Option<Vec<(i64, i64)>> = None;
        let mut changes = 0;
        for step in 0..200 {
            let pan = -37.3 + step as f32 * 0.137;
            let at = (origin(16.4 + pan), origin(9.8 - pan / 3.0), w, h);
            // Layout snaps each edge of the picture's box.
            let mut now = vec![(dev(at.0 + w) - dev(at.0), dev(at.1 + h) - dev(at.1))];
            for id in [(0, 0), (1, 2), (5, 7), (9, 10)] {
                let (cell, _) = place(full, tile_rect(full, id), at, scale).unwrap();
                now.push((dev(cell.2), dev(cell.3)));
            }
            changes += was.as_ref().is_some_and(|w| *w != now) as usize;
            was = Some(now);
        }
        changes
    }

    #[test]
    fn a_pan_from_a_snapped_origin_keeps_every_size() {
        for scale in [1.0, 1.5, 2.0] {
            assert_eq!(resizes_in_a_pan(scale, true), 0, "scale {scale}");
            // Unsnapped, the picture and tiles stretch a pixel back and forth.
            assert!(resizes_in_a_pan(scale, false) > 50, "scale {scale}");
        }
    }

    #[test]
    fn visible_tiles_are_the_ones_in_view_center_first() {
        let size = (4096, 4096);
        // The middle eighth: pixels 1792..2304, tiles 3 and 4 each way.
        let t = visible_tiles(size, (0.4375, 0.4375, 0.5625, 0.5625));
        assert_eq!(t.len(), 4);
        assert!(
            t.iter()
                .all(|&(c, r)| (3..=4).contains(&c) && (3..=4).contains(&r))
        );
        // Off center: the tile holding the center comes first.
        let t = visible_tiles(size, (0.0, 0.0, 0.3, 0.2));
        assert_eq!(t[0], (1, 0));
        assert_eq!(t.len(), 3 * 2);
        assert!(visible_tiles(size, (0.5, 0.5, 0.5, 0.9)).is_empty());
    }

    #[test]
    fn the_ring_is_the_tiles_one_past_the_view() {
        let size = (4096, 4096);
        // Tiles 3 and 4 each way in view: the ring is 2..=5 each way, less those four.
        let ring = ring_tiles(size, (0.4375, 0.4375, 0.5625, 0.5625));
        assert_eq!(ring.len(), 16 - 4);
        assert!(ring.iter().all(|&(c, r)| (2..=5).contains(&c)
            && (2..=5).contains(&r)
            && !((3..=4).contains(&c) && (3..=4).contains(&r))));
        // At the image's corner it stops at the edges.
        let mut ring = ring_tiles(size, (0.0, 0.0, 0.1, 0.1));
        ring.sort();
        assert_eq!(ring, [(0, 1), (1, 0), (1, 1)]);
        // The whole image in view: nothing past it.
        assert!(ring_tiles(size, (0.0, 0.0, 1.0, 1.0)).is_empty());
    }

    #[test]
    fn tiles_only_past_the_working_copy() {
        // A 2400 px view of a 7992 px scan, shown 1200 points wide.
        assert!(!wants_tiles(1200.0, 2400, 7992, 1.0));
        // On a 2x screen the same width is 2400 pixels: still the view's own.
        assert!(!wants_tiles(1200.0, 2400, 7992, 2.0));
        assert!(wants_tiles(1300.0, 2400, 7992, 2.0));
        assert!(wants_tiles(2600.0, 2400, 7992, 1.0));
        // A view that is the whole image never needs them.
        assert!(!wants_tiles(9000.0, 2400, 2400, 2.0));
    }

    #[test]
    fn visible_part_clips_the_image_to_the_viewer() {
        // Fitted: all of it.
        assert_eq!(
            visible_part((800.0, 600.0), (100.0, 50.0, 600.0, 500.0)),
            Some((0.0, 0.0, 1.0, 1.0))
        );
        // Zoomed 4x about the center of a 1000 x 1000 viewer.
        let p = visible_part((1000.0, 1000.0), (-1500.0, -1500.0, 4000.0, 4000.0)).unwrap();
        assert_eq!(p, (0.375, 0.375, 0.625, 0.625));
        assert_eq!(visible_part((100.0, 100.0), (200.0, 0.0, 50.0, 50.0)), None);
    }
}
