//! The Rich style's grain: tileable grayscale noise around mean grey with its 3.5% opacity baked
//! in (tools/gen-grain.py writes the tiles), laid over the window ground, the cards, the Scan
//! button and empty states with normal alpha. Never over pictures: not the viewer, thumbnails,
//! the histogram or color readouts.
//!
//! GPUI cannot tile an image, so the tile is repeated 4 x 4 into one sheet when first drawn, and
//! a surface paints that sheet at its natural size from its top left corner, once for anything
//! up to 1024 points a side (most cards) and as a grid beyond that.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use gpui_kit::*;

use super::{Palette, effects};

static TILE_1X: &[u8] = include_bytes!("../../assets/textures/grain.png");
static TILE_2X: &[u8] = include_bytes!("../../assets/textures/grain@2x.png");

/// The tile's size in points.
const TILE: f32 = 256.;
/// Tiles across (and down) the sheet.
const SHEET_TILES: u32 = 4;

/// Whether the window is on a 2x display, so the sheet is made from the @2x tile.
static HIDPI: AtomicBool = AtomicBool::new(true);

/// Picks the tile for the window's scale factor; call it as the window draws.
pub fn set_scale(scale: f32) {
    HIDPI.store(scale > 1.5, Ordering::Relaxed);
}

fn sheet() -> Arc<RenderImage> {
    static SHEET_1X: OnceLock<Arc<RenderImage>> = OnceLock::new();
    static SHEET_2X: OnceLock<Arc<RenderImage>> = OnceLock::new();
    if HIDPI.load(Ordering::Relaxed) {
        SHEET_2X.get_or_init(|| tiled(TILE_2X)).clone()
    } else {
        SHEET_1X.get_or_init(|| tiled(TILE_1X)).clone()
    }
}

/// The tile `png` (grey + alpha) repeated into a sheet of [`SHEET_TILES`] a side.
fn tiled(png: &[u8]) -> Arc<RenderImage> {
    let tile = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .expect("the grain tile is a valid PNG")
        .to_luma_alpha8();
    let (w, h) = tile.dimensions();
    let sheet = image::RgbaImage::from_fn(w * SHEET_TILES, h * SHEET_TILES, |x, y| {
        let [g, a] = tile.get_pixel(x % w, y % h).0;
        // Grey, so the BGRA order GPUI expects is the same.
        image::Rgba([g, g, g, a])
    });
    Arc::new(RenderImage::new(vec![image::Frame::new(sheet)]))
}

/// Grain over the element it is the first child of (its content draws over it), `strength`
/// times the style's own, clipped to the element with `radius` corners. None in Flat.
pub fn grain(p: &Palette, strength: u8, radius: Pixels) -> Option<AnyElement> {
    let layers = effects::grain(p)? * strength;
    Some(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| paint(bounds, layers, radius, window),
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element(),
    )
}

fn paint(bounds: Bounds<Pixels>, layers: u8, radius: Pixels, window: &mut Window) {
    let image = sheet();
    let side = px(TILE * SHEET_TILES as f32);
    let cols = (bounds.size.width / side).ceil().max(1.) as usize;
    let rows = (bounds.size.height / side).ceil().max(1.) as usize;
    // One sheet covers the element: its corners can be rounded. A grid's inner edges must not
    // be, and the large surfaces that need one have square corners or a corner mask.
    let radii = if cols * rows == 1 {
        Corners::all(radius)
    } else {
        Corners::default()
    };
    for _ in 0..layers {
        for row in 0..rows {
            for col in 0..cols {
                let at = bounds.origin + point(side * col as f32, side * row as f32);
                let cell = Bounds::new(at, size(side, side));
                let visible = bounds.intersect(&cell);
                let _ = window.paint_image(visible, cell, radii, image.clone(), 0, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{TILE_1X, TILE_2X, tiled};

    #[test]
    fn tiles_are_mean_grey_at_3_5_percent() {
        for (png, side) in [(TILE_1X, 256), (TILE_2X, 512)] {
            let t = image::load_from_memory_with_format(png, image::ImageFormat::Png)
                .unwrap()
                .to_luma_alpha8();
            assert_eq!(t.dimensions(), (side, side));
            let n = (side * side) as f64;
            let mean = t.pixels().map(|p| p.0[0] as f64).sum::<f64>() / n;
            assert!((mean - 128.).abs() < 2., "mean {mean}");
            assert!(t.pixels().all(|p| p.0[1] == 9), "alpha 9/255 = 3.5%");
        }
    }

    #[test]
    fn the_sheet_repeats_the_tile() {
        let s = tiled(TILE_1X);
        let size = s.size(0);
        assert_eq!(
            (i32::from(size.width), i32::from(size.height)),
            (1024, 1024)
        );
        let bytes = s.as_bytes(0).unwrap();
        let px = |x: usize, y: usize| &bytes[(y * 1024 + x) * 4..][..4];
        assert_eq!(px(3, 5), px(3 + 256, 5 + 512));
    }
}
