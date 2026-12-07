//! Tiles of the full-resolution render, for zoom past the working copy's resolution: the
//! viewer shows the scaled working copy, and over it the tiles it can see, rendered from the
//! whole scan on a worker and kept per document until the render key changes. Each tile carries
//! its own clipping and dust mask overlays, the matching parts of the full-size overlays.

use std::collections::HashMap;
use std::sync::Arc;

use flexdrum_imaging::develop::{self, RepairKey};
use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::tile::{self, Rect, SharedRepair};
use gpui_kit::RenderImage;

use crate::render::{self, ClipMap, ViewColor};

/// Side of a tile, full-resolution pixels.
pub const TILE: usize = 512;
/// Tiles kept per document (about 1 MB each): those in view stay when there are more.
const KEEP: usize = 96;
/// Most tiles one worker job renders, so a pan soon gets the tiles it now needs.
const BATCH: usize = 8;
/// Whole-scan dust repairs kept per document: the picture's and the "before"'s.
const REPAIRS: usize = 2;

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
    /// Which of its pixels are clipped, in the output space.
    clip: Arc<ClipMap>,
    pub shadows: Option<Arc<RenderImage>>,
    pub highlights: Option<Arc<RenderImage>>,
    pub dust: Option<Arc<RenderImage>>,
    /// The overlays made (shown or None).
    made: Overlays,
}

/// A document's whole-scan dust repairs, by repair key, shared by its tiles and its "before"
/// tiles.
#[derive(Default)]
pub struct Repairs(Vec<(RepairKey, Arc<SharedRepair>)>);

impl Repairs {
    fn get(&self, key: &RepairKey) -> Option<Arc<SharedRepair>> {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, r)| r.clone())
    }

    fn keep(&mut self, key: RepairKey, r: Arc<SharedRepair>) {
        self.0.retain(|(k, _)| *k != key);
        self.0.push((key, r));
        if self.0.len() > REPAIRS {
            self.0.remove(0);
        }
    }
}

/// One document's tiles of one setting.
#[derive(Default)]
pub struct Tiles {
    /// The render key the tiles are of (see `Doc::rendered_key`).
    key: u64,
    /// The full render's size, pixels (oriented as shown).
    size: (usize, usize),
    tiles: HashMap<TileId, Tile>,
    /// A worker job is rendering tiles.
    pub busy: bool,
}

impl Tiles {
    /// Starts over for render `key` of an image `size` pixels; nothing changes when it is
    /// the key the tiles already are of.
    pub fn reset(&mut self, key: u64, size: (usize, usize)) {
        if self.key != key || self.size != size {
            self.key = key;
            self.size = size;
            self.tiles.clear();
        }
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
    pub fn missing(&self, wanted: &[TileId], want: Overlays) -> Vec<TileId> {
        wanted
            .iter()
            .filter(|t| self.tiles.get(t).is_none_or(|t| !t.made.covers(want)))
            .take(BATCH)
            .copied()
            .collect()
    }

    /// Takes in a job's result when it is of the current key; tiles out of `keep` go first
    /// when there are too many. A dust repair it found goes to `repairs`.
    pub fn land(&mut self, done: TileJobDone, keep: &[TileId], repairs: &mut Repairs) {
        self.busy = false;
        if let Some((k, r)) = done.repair {
            repairs.keep(k, r);
        }
        if done.key != self.key {
            return;
        }
        self.tiles.extend(done.tiles);
        if self.tiles.len() > KEEP {
            self.tiles.retain(|id, _| keep.contains(id));
        }
    }

    /// A job rendering `ids` of `doc` under `setting` (or only adding the overlays `want` asks
    /// for to those already rendered), as of render `key`.
    pub fn job(
        &self,
        doc: Arc<ScanDocument>,
        setting: ImageSetting,
        color: ViewColor,
        ids: Vec<TileId>,
        want: Overlays,
        repairs: &Repairs,
    ) -> TileJob {
        let repair = develop::repair_key(&setting, doc.dpi);
        let shared = repair.as_ref().and_then(|k| repairs.get(k));
        let have = ids
            .into_iter()
            .map(|id| (id, self.tiles.get(&id).cloned()))
            .collect();
        TileJob {
            key: self.key,
            size: self.size,
            doc,
            setting,
            color,
            have,
            want,
            repair,
            shared,
        }
    }
}

/// Tiles to render on a worker.
pub struct TileJob {
    key: u64,
    size: (usize, usize),
    doc: Arc<ScanDocument>,
    setting: ImageSetting,
    color: ViewColor,
    /// The tiles to make, with what there is of each.
    have: Vec<(TileId, Option<Tile>)>,
    want: Overlays,
    repair: Option<RepairKey>,
    shared: Option<Arc<SharedRepair>>,
}

/// What a [`TileJob`] made.
pub struct TileJobDone {
    key: u64,
    tiles: Vec<(TileId, Tile)>,
    /// A shared dust repair it found, to keep for the next jobs.
    repair: Option<(RepairKey, Arc<SharedRepair>)>,
}

impl TileJob {
    /// Renders the tiles, several at once, through the viewer's display conversion.
    pub fn run(self) -> TileJobDone {
        let linear = &self.doc.image;
        let dpi = self.doc.dpi;
        // The whole-scan repair, found once, when a tile is rendered or gets the dust overlay.
        let needs = self.want.dust || self.have.iter().any(|(_, t)| t.is_none());
        let mut found = None;
        let shared = match (&self.shared, &self.repair) {
            (Some(r), _) => Some(r.clone()),
            (None, Some(k)) if needs => tile::shared_repair(linear, &self.setting, dpi).map(|r| {
                let r = Arc::new(r);
                found = Some((k.clone(), r.clone()));
                r
            }),
            _ => None,
        };
        let maker = TileMaker {
            linear,
            setting: &self.setting,
            dark: self.doc.dark_std_dev(),
            dpi,
            color: &self.color,
            shared: shared.as_deref(),
            size: self.size,
        };
        let want = self.want;
        let tiles = std::thread::scope(|s| {
            let handles: Vec<_> = self
                .have
                .into_iter()
                .map(|(id, have)| {
                    let maker = &maker;
                    s.spawn(move || (id, maker.make(tile_rect(maker.size, id), have, want)))
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        TileJobDone {
            key: self.key,
            tiles,
            repair: found,
        }
    }
}

/// What a tile is made from.
struct TileMaker<'a> {
    linear: &'a Image,
    setting: &'a ImageSetting,
    dark: f32,
    dpi: f64,
    color: &'a ViewColor,
    /// The whole-scan dust repair; None when the setting repairs nothing.
    shared: Option<&'a SharedRepair>,
    /// The full render's size.
    size: (usize, usize),
}

impl TileMaker<'_> {
    /// The tile at `rect`: `have` or a new render, with the overlays `want` asks for that it
    /// lacks.
    fn make(&self, rect: Rect, have: Option<Tile>, want: Overlays) -> Tile {
        let mut t = have.unwrap_or_else(|| {
            let (img, gray) = tile::develop_rect(
                self.linear,
                self.setting,
                self.dark,
                self.dpi,
                self.shared.map(|r| &r.patch),
                rect,
            );
            let (image, out) = self
                .color
                .show(img, develop::color_source(self.setting), gray);
            Tile {
                image,
                clip: Arc::new(ClipMap::of(&out)),
                shadows: None,
                highlights: None,
                dust: None,
                made: Overlays::default(),
            }
        });
        let clip = |hi: bool| t.clip.any(hi).then(|| t.clip.overlay(hi));
        if want.shadows && !t.made.shadows {
            t.shadows = clip(false);
        }
        if want.highlights && !t.made.highlights {
            t.highlights = clip(true);
        }
        if want.dust && !t.made.dust {
            t.dust = self
                .shared
                .and_then(|r| dust_rgba(r, self.setting, self.size, rect))
                .map(render::new_image);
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
    use flexdrum_imaging::develop::{Dust, DustDetector, Film, develop};
    use flexdrum_imaging::dust_edits::{DustEdits, Stroke};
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
            },
        );
        develop::set_dust_edits(
            &mut s,
            Some(&DustEdits {
                width: 160,
                height: 120,
                strokes: vec![Stroke {
                    add: true,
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
    /// in every orientation and skewed.
    #[test]
    fn tile_overlays_equal_the_full_size_overlays() {
        let linear = scan(160, 120);
        let color = ViewColor::unmanaged();
        let all = Overlays {
            shadows: true,
            highlights: true,
            dust: true,
        };
        for detector in [DustDetector::Classic, DustDetector::Auto] {
            for (rotation, mirror, skew) in [(0, false, 0.0), (1, true, 0.0), (3, false, 3.5)] {
                let what = format!("{detector:?} r{rotation} m{mirror} skew {skew}");
                let s = setting(detector, rotation, mirror, skew);
                let whole = develop(&linear, &s, 2.0, 2400.0, true);
                let size = (whole.image.width, whole.image.height);
                let source = develop::color_source(&s);
                let (shown, out) = color.show(whole.image, source, whole.gray);
                let clip = ClipMap::of(&out);
                let mask = whole.dust.expect("the setting repairs");
                assert!(mask.marked() > 0, "{what}");
                let full = [
                    (bytes(&shown), "picture"),
                    (clip.rgba(false).into_raw(), "shadows"),
                    (clip.rgba(true).into_raw(), "highlights"),
                    (render::dust_rgba(&mask).into_raw(), "dust"),
                ];
                for (px, name) in &full[1..] {
                    assert!(px.iter().any(|&b| b != 0), "{what}: no {name} to compare");
                }
                let shared = tile::shared_repair(&linear, &s, 2400.0).unwrap();
                let maker = TileMaker {
                    linear: &linear,
                    setting: &s,
                    dark: 2.0,
                    dpi: 2400.0,
                    color: &color,
                    shared: Some(&shared),
                    size,
                };
                let side = 48;
                for ty in (0..size.1).step_by(side) {
                    for tx in (0..size.0).step_by(side) {
                        let r = (tx, ty, side.min(size.0 - tx), side.min(size.1 - ty));
                        let t = maker.make(r, None, all);
                        let empty = vec![0; r.2 * r.3 * 4];
                        let parts = [
                            Some(bytes(&t.image)),
                            t.shadows.as_deref().map(bytes),
                            t.highlights.as_deref().map(bytes),
                            t.dust.as_deref().map(bytes),
                        ];
                        for (part, (px, name)) in parts.into_iter().zip(&full) {
                            let want = crop(px, size.0, r);
                            let got = part.unwrap_or_else(|| empty.clone());
                            assert!(got == want, "{what}: {name} of tile {r:?}");
                        }
                    }
                }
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
        let maker = TileMaker {
            linear: &linear,
            setting: &s,
            dark: 2.0,
            dpi: 2400.0,
            color: &color,
            shared: Some(&shared),
            size: (160, 120),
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
        let tiles = Tiles {
            key: 1,
            size: (160, 120),
            tiles: HashMap::from([((2, 0), right)]),
            busy: false,
        };
        assert!(tiles.missing(&[(2, 0)], lo).is_empty());
        assert_eq!(tiles.missing(&[(2, 0)], dust), [(2, 0)]);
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
