//! Tiles of the full-resolution render, for zoom past the working copy's resolution: the
//! viewer shows the scaled working copy, and over it the tiles it can see, rendered from the
//! whole scan on a worker and kept per document until the render key changes.

use std::collections::HashMap;
use std::sync::Arc;

use flexdrum_imaging::develop::{self, RepairKey};
use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::repair::Patch;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::tile::{self, Rect};
use gpui_kit::RenderImage;

use crate::render::ViewColor;

/// Side of a tile, full-resolution pixels.
pub const TILE: usize = 512;
/// Tiles kept per document (about 1 MB each): those in view stay when there are more.
const KEEP: usize = 96;
/// Most tiles one worker job renders, so a pan soon gets the tiles it now needs.
const BATCH: usize = 8;

/// A tile's column and row.
pub type TileId = (u32, u32);

/// One document's tiles.
#[derive(Default)]
pub struct Tiles {
    /// The render key the tiles are of (see `Doc::rendered_key`).
    key: u64,
    /// The full render's size, pixels (oriented as shown).
    size: (usize, usize),
    tiles: HashMap<TileId, Arc<RenderImage>>,
    /// A worker job is rendering tiles.
    pub busy: bool,
    /// The dust repair every tile of the scan shares under a repair key, found on the whole
    /// scan.
    patch: Option<(RepairKey, Arc<Patch>)>,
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

    pub fn get(&self, id: TileId) -> Option<&Arc<RenderImage>> {
        self.tiles.get(&id)
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    /// Of `wanted`, the tiles not yet rendered, at most a batch.
    pub fn missing(&self, wanted: &[TileId]) -> Vec<TileId> {
        wanted
            .iter()
            .filter(|t| !self.tiles.contains_key(t))
            .take(BATCH)
            .copied()
            .collect()
    }

    /// Takes in a job's result when it is of the current key; tiles out of `keep` go first
    /// when there are too many.
    pub fn land(&mut self, done: TileJobDone, keep: &[TileId]) {
        self.busy = false;
        if let Some(p) = done.patch {
            self.patch = Some(p);
        }
        if done.key != self.key {
            return;
        }
        self.tiles.extend(done.tiles);
        if self.tiles.len() > KEEP {
            self.tiles.retain(|id, _| keep.contains(id));
        }
    }

    /// A job rendering `ids` of `doc` under `setting`, as of render `key`.
    pub fn job(
        &self,
        doc: Arc<ScanDocument>,
        setting: ImageSetting,
        color: ViewColor,
        ids: Vec<TileId>,
    ) -> TileJob {
        let repair = develop::repair_key(&setting, doc.dpi);
        let patch = self
            .patch
            .as_ref()
            .filter(|(k, _)| repair.as_ref() == Some(k))
            .map(|(_, p)| p.clone());
        TileJob {
            key: self.key,
            size: self.size,
            doc,
            setting,
            color,
            ids,
            repair,
            patch,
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
    ids: Vec<TileId>,
    repair: Option<RepairKey>,
    patch: Option<Arc<Patch>>,
}

/// What a [`TileJob`] made.
pub struct TileJobDone {
    key: u64,
    tiles: Vec<(TileId, Arc<RenderImage>)>,
    /// A shared dust repair it found, to keep for the next jobs.
    patch: Option<(RepairKey, Arc<Patch>)>,
}

impl TileJob {
    /// Renders the tiles, several at once, through the viewer's display conversion.
    pub fn run(self) -> TileJobDone {
        let linear = &self.doc.image;
        let (dark, dpi) = (self.doc.dark_std_dev(), self.doc.dpi);
        let mut found = None;
        let patch = match (&self.patch, &self.repair) {
            (Some(p), _) => Some(p.clone()),
            (None, Some(k)) => tile::shared_patch(linear, &self.setting, dpi).map(|p| {
                let p = Arc::new(p);
                found = Some((k.clone(), p.clone()));
                p
            }),
            (None, None) => None,
        };
        let source = develop::color_source(&self.setting);
        let render = |id: TileId| {
            let (img, gray) = tile::develop_rect(
                linear,
                &self.setting,
                dark,
                dpi,
                patch.as_deref(),
                tile_rect(self.size, id),
            );
            (id, self.color.to_screen(img, source, gray))
        };
        let tiles = std::thread::scope(|s| {
            let handles: Vec<_> = self
                .ids
                .iter()
                .map(|&id| s.spawn(move || render(id)))
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        TileJobDone {
            key: self.key,
            tiles,
            patch: found,
        }
    }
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
